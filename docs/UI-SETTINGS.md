# The settings and debug window

**Status: design.** The window is Bevy UI over the interface's own pictures,
which is [`docs/UI-PARTS.md`](UI-PARTS.md); this document is the screen itself —
the rows, the pages, what a click means, the debug page and what is saved. None
of it is built.

The point of drawing it from the game's parts is not decoration. SWTOR's
windows are the right proportions for SWTOR's font at SWTOR's sizes, and every
part is already in the archives: the frame, the row plates, the arrow, the tab,
the key cap. A window assembled from them belongs on the screen without anyone
drawing a thing.

- [1. What exists today](#1-what-exists-today)
- [2. Where it is drawn](#2-where-it-is-drawn)
- [3. The rows](#3-the-rows)
- [4. Pages](#4-pages)
- [5. Input](#5-input)
- [6. The debug page](#6-the-debug-page)
- [7. Saving, and what a menu must not save](#7-saving-and-what-a-menu-must-not-save)
- [8. Failure paths](#8-failure-paths)
- [9. Build order](#9-build-order)
- [10. Open questions](#10-open-questions)

## 1. What exists today

The screen is already a model and a view, and the model is the part worth
keeping exactly as it is.

- `input::options::Menu` holds `open`, `cursor`, `awaiting`, `note`, `dirty`,
  the action-style flag, the player models, the subtitle style and the gameplay
  settings. It has no drawing code and is tested without a window
  (`crates/input/src/options.rs`).
- `Menu::lines(&profiles)` turns the whole screen into text: a header, a blank
  line, one line per row in `ROWS` (thirty-nine), each with the cursor marked
  and the value in `< >`, a blank, then the note.
- `Menu::nav(Nav, &mut [Profile]) -> Outcome` changes a value or names what the
  viewer must do (`StyleChanged`, `LoadoutChanged`, `OpenCreator`,
  `OpenSpawner`, `RemoveEnemies`, `AreaChanged`, …). `Menu::capture` takes the
  next key or button and binds it.
- `viewer_hud` draws it as a 660 by 620 panel: a `window.frame` picture behind,
  `MENU_ROWS` (the row count plus four) text lines on top (`menu_frame`). The
  viewer rebuilds `hud::Menu { rows }` every frame from `Menu::lines`.
- Saving is `Menu::dirty` on close, into `input::settings_dir()`:
  `keyboard_mouse.txt` and `gamepad.txt` (or the `_action` or `_tactical`
  pair), `style.txt`,
  `subtitles.txt`, `gameplay.txt`.

Two properties of that list matter. Every value is already owned somewhere
else, and every row already has a label and a value; the window needs no new
source of truth. And the rows are already `Part` entities with a row index, so
a plate, a tint and a click can hang off the same entity the text already
hangs off.

## 2. Where it is drawn

A change inside `menu_frame`, not a new subsystem:

- The backdrop becomes a nine-sliced `window.frame`. That alone makes the frame
  the game's.
- Each row gets a plate, so the text and its background share a rectangle and
  the cursor's row can be tinted.
- The palette comes from `GameData::colour_table`, read once at start-up: the
  game's own names and hex values, no player involved. It is read in `openhero`,
  which already depends on `flash_hud` and loads the font, and handed to
  `viewer_hud` as a resource; the HUD's hardcoded `white`, `gold`, `dim` and
  `edge` stay as the fallback.
- The text is `SWTOREuro`, which `apply_game_ui_font` puts on every new
  `TextFont` already.

`docs/UI-PARTS.md` §3 names the picture and the cut for each part, §5 covers
slicing and the `slices.txt` table, and §6 covers the node structure. What is
left here is what the parts are *for*.

## 3. The rows

`ROWS` is the list, and its order is the menu's order. A row added in
`input/options.rs` is a row the window grows, because both are driven from the
same array.

On 29 December 2026 `ROWS` has 103 rows. 36 of them are bindings, 66 are
settings and actions, and the last one is the reset. The tables in this section
and the page counts in the next one describe the older list of 39 rows, which
this design was planned around.

These rows belong to the action style and the ability wheel:

- **Rules:** the preset and the ten rule switches.
- **Ground abilities:** "Ground Abilities on the Target" and the quick cast mode.
- **Camera:** shoulder offset, height, shoulder side, the changing field of view,
  and free orbit out of combat.
- **Controls:** dodge on a double tap, repeating light attacks while the button is
  held, and the bar layout.
- **Display:** crosshair opacity, the key over what you can use, the minimal
  HUD and the compass.
- **Ability wheel:** the wheel itself and its slow motion.
- **Bindings:** Attack, "Block or aim (hold)", Dodge, Bash, Break free, Swap
  shoulder, Bar swap, "Abilities 7 to 12 (hold)", "Ability wheel (hold)", Take
  cover, Lock target, "Action camera on/off" and "Free the cursor".

The four held actions for turning and strafing are in every style. The options
screen lists them as "Turn left (hold)", "Turn right (hold)", "Strafe left
(hold)" and "Strafe right (hold)", and the Preferences window has them on the
Movement & Camera page of the Key Bindings tab. Their default keys are A, D, Q
and E. The Action style's defaults have no strafe key, because Q blocks and E
groups the abilities there. The files `keyboard*.txt` in the settings folder
save them as `turn_left`, `turn_right`, `strafe_left` and `strafe_right`. A
file from before these actions gets the default keys once, unless a key already
does something else. The line `steer_keys true` records that, so that a key the
player removes stays removed.

"Hide or show the HUD" is in every style too. Its default key is Alt+Z, and a
gamepad has no default button for it. The Preferences window has it on the
Targeting & Interface page of the Key Bindings tab. The files save it as
`toggle_hud`. An older keyboard file gets the default key once, and the line
`hud_key true` records that.

The upscaler and dynamic resolution settings have no row in `ROWS`. The player
finds them on the Graphics page of the Preferences window. Three controls there
are greyed out when they would do nothing:

- Dynamic Resolution can be changed only while the upscaler is FSR 1.0.
- Target Frame Rate can be changed only while the upscaler is FSR 1.0 and Dynamic
  Resolution is on. The value 0 is shown as "Auto". One step up from Auto is 20.
- Upscaling Quality cannot be changed while Dynamic Resolution is on with
  FSR 1.0, because the resolution is then automatic.

The settings for menus on a gamepad have no row in `ROWS` either. They are on the
Gamepad Menus page of the Addons tab, and
[`CONFIGURATION.md`](CONFIGURATION.md#gamepad-menu-settings) lists them. The older
screen opens only while the game's interface is off, and the windows they are for
do not exist then. For the same reason `ROWS` has no binding rows for the actions
that open windows, such as Mail and Codex. The Preferences window has those ten rows
on the Targeting & Interface page of the Key Bindings tab. No layout has a default
key or button for them.

`preferences_ui::menu_focus_settings` turns the saved settings into the
`MenuFocusSettings` resource, which the menus read. The Preferences system calls it
in every frame, also while its window is closed. The settings therefore reach the
menus at the start of the program and after Apply or OK. Two rules apply there:

- The menu focus stays on while Preferences, the Escape menu, the defeat window,
  character select or the character creator is open, even if the player switched
  it off. Nobody can lock themselves out of the option in this way.
- A and B trade places only while neither is down. The press on Apply thus ends
  as the button it began as.

SWTOR's own Preferences window greys out an option by itself. Each option record
can name other options and the values they must have. That window shows an Auto
target as the number 0.

The player finds the action style and ability wheel settings on
the Action Style and Combat pages of the Addons tab, and
[`ACTION-CAMERA-DESIGN.md`](ACTION-CAMERA-DESIGN.md) describes them.

| widget | how many | rows |
|---|---|---|
| toggle | 7 | Cloth physics, God mode, Autoplay, Invert Y, Subtitles above, Sharpen, 2x upscale |
| stepper `< value >` | 10 | Combat style, Player model, Loadout, Discipline, Mouse speed, Stick speed, Dead zone, Subtitle size, Backing, Speaker colour |
| binding | 17 | Attack (hold), Block, Dodge, One-button rotation, Ability 1-6, Lock target, Next/previous target, Action camera, Sprint, Walk, Interact |
| action | 4 | Character creator, Spawn an enemy, Remove all enemies, Test area |
| — | 1 | Reset |

Seven toggles, ten steppers, seventeen bindings, four actions and the reset:
thirty-nine.

A binding row is wider than the others because it holds two values, as `lines()`
does: `Attack (hold)   keys: LMB   pad: RT`. The two are bound separately — a
keyboard press rebinds `profiles[KEYBOARD]`, a pad button `profiles[PAD]` — so
the row is one label and two key caps, and `Menu::capture` decides which scheme
a press belongs to.

The value source for each group is already fixed:

| rows | value lives in | changed through |
|---|---|---|
| Style | `Menu::action_style` | `Outcome::StyleChanged` (swaps rules, camera, controls) |
| Player model | `Menu::players[player]` | `Outcome::PlayerChanged` |
| Loadout, Discipline | `Menu::gameplay` | `Outcome::LoadoutChanged` |
| Cloth, God, Autoplay | `Menu::gameplay` | `ClothChanged`, `GodModeChanged`, `AutoplayChanged` |
| Mouse speed, Stick speed, Dead zone, Invert Y | `profiles[KEYBOARD]`, `profiles[PAD]` | `Menu::dirty`, saved on close |
| Subtitles (four rows), Sharpen, 2x upscale | `Menu::subtitle` | `Menu::dirty`, `subtitles.txt` |
| Bind(…) | `profiles[*].binds` | `Menu::capture` |
| Character creator, Spawn, Remove, Test area | — | `OpenCreator`, `OpenSpawner`, `RemoveEnemies`, `AreaChanged` |
| Reset | — | the defaults |

## 4. Pages

Thirty-nine rows do not fit a 620-pixel panel, so the window is **tabbed**:

| page | rows | count |
|---|---|---|
| *Play* | style, model, creator, loadout, discipline, cloth, god, autoplay, spawn, remove, test area | 11 |
| *Controls* | the seventeen bindings in two columns, then reset | 18 |
| *Screen* | mouse, stick, dead zone, invert, the four subtitle rows, sharpen, upscale | 10 |
| *Debug* | new rows only (§6) | — |

A page is a `Node` per page, with `Display::None` on the ones not shown, and the
tab strip is two pictures with the current tab tinted. The cursor walks the
current page's rows; `Nav::Up`/`Down` at the page's edge moves to the next page
rather than wrapping silently.

Every row is spawned once and rewritten in place: one system reads the model and
writes each row's `Text`, its tint and its page's visibility. Nothing is
respawning per frame, and no row's rectangle is recomputed by hand — flex
layout owns it.

The label and the value are two `Text`s inside the row, not one, and the model
already splits them:

```rust
// input: one row's two halves, without the marks the text panel adds.
pub fn row_text(&self, row: usize, profiles: &[Profile]) -> (String, String);
```

`lines()` is built on it — it pads the label to 22 columns and adds the `< >`
and `(Enter …)` marks — so the panel and the window cannot disagree about what
a row says, and a test checks both halves appear for every row. Splitting the
formatted line in the viewer instead would be a guess about column widths.

## 5. Input

Keys and the pad already work: `Menu::nav` and `Menu::capture` are the screen's
input, and the viewer's own systems feed them (arrows, Enter, Esc, D-pad, A, B).
Nothing about that changes. What is new is the mouse, and Bevy answers it:

- A row is a `Button` with `Interaction`. The talk wheel already works this way
  (`Interaction` per choice, `RelativeCursorPosition` for the wheel), so it is
  the project's own idiom. There is no hit table to maintain: the rectangle
  Bevy laid out is the rectangle that clicks.
- A click on a stepper's left or right half is `Nav::Left`/`Nav::Right`; a
  click on a binding row starts `capture`; a click anywhere else on a row is
  `Nav::Select`. The model does not learn that a mouse exists, so a click can
  never do something a key cannot — the property that keeps co-op and scripted
  runs identical to play.
- `RelativeCursorPosition` on the window gives the wheel a page scroll when a
  page overflows, and the window clips with `Overflow::clip` so a long page
  cannot paint outside its frame.
- Rebinding shows the awaited row as `press a key…` and its plate in the
  highlight colour. `Menu::capture` puts the outcome in `note`, including a
  clash (`LMB is now Attack; it was Dodge (now unbound).`), so the window only
  renders `awaiting` and the note.

A gamepad cursor is not needed: the pad already moves the cursor between rows.

## 6. The debug page

The debug page is the same window with rows that act on the running program, and
it is the reason the window is data rather than art. Its rows are what has no
row today.

**Switches that are an environment variable today.**

- `viewer::state::AreaMaterials` already carries `enabled` ("whether the
  occlusion pass runs"), and only `viewer::occlusion_enabled()` seeds it from
  `OPENHERO_OCCLUSION`. A row that flips the field works today.
- `OPENHERO_FLASH_HUD` is the harder one: the Flash HUD's plugin decides at
  `Plugin::build` whether its systems exist, so a live toggle means the plugin
  registers them always and a resource decides whether they act.

Both are small, separate changes, and worth doing: a switch you must restart to
find out about is a switch nobody uses.

**Actions.** `console`'s command queue already has `dump`, `screenshot`, `film`
and `arena`; a row can push the same command the script language does, which
makes the debug page a front end for the command queue rather than a second one.

**Readouts.** The vitals the console plugin already samples (frame times,
hitches, memory, the views drawn, assets alive) are written only when a dump
happens, and the occlusion pass already prints its line (`12 of 412 placed props
hidden … pass 0.08 ms/frame smoothed`). In a Bevy window a readout is a `Text`
one system rewrites, so a live page costs nothing beyond that system.

The rows the viewer already has — god mode, autoplay, cloth physics, the
spawner, the test area — stay on the *Play* page. The debug page does not repeat
them.

What a debug page must not become is a second `tor`. The diagnostics that need
no window (`tor walk`, `tor materials`, `tor occlusion`, `tor lights`,
`tor probe`) are already commands, and their in-process halves are what a row
would call; a row that shells out to a binary is not a debug control.

## 7. Saving, and what a menu must not save

Saving does not move. `Menu::dirty` on close writes the same five files in
`input::settings_dir()`, and a click changes a value the same way a key does, so
a click is saved by the same rule.

The HUD's own options window has a *Testing* page. Its "Unlock All Appearances"
row makes every armor and weapon style usable in the Wardrobe, collected or
not. It is off by default and is saved in `gameplay.txt` as
`unlock_all_appearances`. The menu described above has no row for it. See
`WARDROBE-TRANSMOG-DESIGN.md`.

Two rules for the debug page:

- **Its switches are session-only** unless a row is explicitly a saved setting.
  A god mode left on from a debug session is a bug report waiting to happen. The
  rows that do persist — god mode and autoplay in `gameplay.txt` — are the Play
  page's, and they keep saving exactly as they do today; a debug row that flips
  the same field does not write the file.
- **The tuning files are not written by the menu.** `data/tuning` is
  hot-reloaded and is the author's (or a mod's) file; a menu that wrote it would
  fight a mod and would silently make a player's folder differ from the stock
  one. If a debug slider wants to move a tuning value, it moves the live value
  for the session and says so in the note; `OPENHERO_TUNING` points a run at
  another folder for anyone who wants to keep it.

## 8. Failure paths

Every one of these keeps the screen usable:

| what fails | what the player sees |
|---|---|
| no install, no sheet, no picture | the flat panel the HUD draws today |
| a slice row missing for a picture | the picture stretched, which is today's behaviour |
| a cut not named yet | a flat fill from the colour table |
| the player resizes the window | flex layout reflows; a sliced frame keeps its corners |

The menu is a convenience, not a dependency: the conversation wheel and the area
picker keep drawing themselves while this is built, and the settings window is
the last of them to move.

## 9. Build order

The model step is in: `Menu::row_text` returns each row's two halves and
`lines()` is built on it, with a test that both appear for every row.

Steps 1 and 2 of [`docs/UI-PARTS.md`](UI-PARTS.md) §10 (the slice table, and
one sliced image as `menu_frame`'s backdrop) come next, because this screen
needs them. Then:

1. **A plate per row, the cursor's tinted.** Check: one screenshot, then the
   same with the cursor moved twice.
2. **Pages and the tab strip.** `Display::None` per page, `Nav::Up`/`Down` at a
   page's edge moving on. Check: four screenshots, one per page.
3. **The mouse.** Rows as `Button`s, clicks to `nav`, `RelativeCursorPosition`
   for the wheel. Check: a click changes a value, a click on a binding row
   starts capture, and the key path still works afterwards.
4. **The debug page.** The two environment variables as resources first, then
   the command-queue rows, then one live readout. Check: `tor`-free, each row's
   effect visible in the log, and the readout changing without a hitch.

## 10. Open questions

- Whether `window.frame`, a 2048 by 1024 picture with its own ornament, is the
  right window for a 660-pixel panel, or whether a plainer plate with a title
  bar reads better at that size.
- Whether the debug page is one page or a second window, since it is the only
  one whose content changes while it is open.
- Whether `gameplay.txt` should keep god mode and autoplay once a debug page
  exists, or whether both become session-only there and the Play page keeps
  them.
- Whether the four pages are the right split, or whether *Controls* wants its
  own window: eighteen rows is the only page that needs scrolling.
