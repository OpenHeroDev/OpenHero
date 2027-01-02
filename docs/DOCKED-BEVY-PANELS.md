# Docked Bevy panels and custom menubar items

OpenHero runs most of SWTOR's interface as the game's own Flash movies inside Ruffle, and it draws its own windows with Bevy. Those windows use SWTOR's interface art, read from the player's game files while the program runs. OpenHero contains none of that art.

This document is the style guide for the Bevy windows. It also says how a window is docked in its frame and how a SWTOR window is rebuilt. For menus built from SWTOR's Flash controls, see [FLASH-MENU-INJECTION-REFERENCE.md](FLASH-MENU-INJECTION-REFERENCE.md). For how SWTOR's movies work, see [SCALEFORM-MOVIE-GUIDE.md](SCALEFORM-MOVIE-GUIDE.md).

## Docking onto shipped Scaleform windows

Shipped Scaleform windows expose target rectangles through `PrefsDockState` in `third_party/ruffle/core/src/external.rs`. `HudThread` updates `PrefsDockState` on each tick, and `SharedHudGpuBridge` synchronizes `overlay.frame_dock` and `overlay.frame_size` with each rendered GPU frame so docked Bevy nodes never drift behind or ahead of the Scaleform texture during window drags or resizes.

1. `CharacterSelect` (`crates/openhero/src/flash/docks.rs::char_select_play_dock`) docks `RESUME` and `LOAD` buttons over `btnPlay` (`PrefsDockState::char_select_play_rect`), where `LOAD` opens the `openhero_load_game` window for the selected character.

The old `PreferencesWindow` overlays (`menubar_dock` and `issue_dock`) are removed because the Preferences window now runs in Bevy UI (`openhero_preferences`).

## Window frames

`crates/openhero/src/flash/window_frame.rs` draws the frames in Bevy. It handles the title, the close button, dragging, the order of the windows and their places. The window draws everything inside the frame.

| `RustFrameChrome` | SWTOR's frame | Used by |
| --- | --- | --- |
| `DockedPanel` | `window_small`, with a black title in a bright bar | Most windows |
| `ModernWindow` | `window`, with a strip for tabs and no title | The character sheet |
| `Dialog` | `common_dialog_window`, the small frame of questions | The Escape menu |
| `Standard` | `StandardWindowFrame`, the older large frame | Preferences and the vendor |

`docks::insets` gives the distance from each edge of the frame to the inside of the window. `docks::modern_window_dock_frac` turns the inside into fractions of the screen.

| Menu ID | Title | Shell size | Module | Notes |
| --- | --- | --- | --- | --- |
| `openhero_preferences` | `PREFERENCES` | Fitted to the stage as it opens | `crates/openhero/src/flash/preferences_ui/` | `Game`, `Key Bindings`, and `Addons` tabs; embeds the Menubar Customizer, Testing actions, and `OptionPageProvider` pages. |
| `openhero_wardrobe` | `WARDROBE` | `1360x840` | `crates/openhero/src/flash/wardrobe_ui.rs` | Outfit slots, 3D preview, 5-column square style tiles with full-bleed icons and top-left uppercase titles, and garment dye controls. |
| `openhero_saber_bench` | `LIGHTSABER WORKBENCH` | Up to `1360x840`, smaller on a small stage | `crates/openhero/src/flash/saber_bench/` | Builds a lightsaber hilt from parts ([SABERS.md](SABERS.md)). |
| `openhero_character` | None | Fitted to the stage as it opens | `crates/openhero/src/flash/sheet_ui/` | The GEAR, OUTFITTER, COMBAT STYLE, LOADOUTS and COMPANION tabs, with the inventory panel or the ability tree and ability list on the right. |
| `openhero_inventory` | `INVENTORY` | Fitted to the stage as it opens | `crates/openhero/src/flash/sheet_ui/` | The INVENTORY, MISSION ITEMS and CURRENCY panel alone. |
| `openhero_escape` | `OPTIONS` | Fitted to the stage as it opens | `crates/openhero/src/flash/game_windows/` | The Escape menu. |
| `openhero_abilities` | `ABILITIES` | Fitted to the stage as it opens | `crates/openhero/src/flash/game_windows/` | The player's abilities with a search box. |
| `openhero_vendor` | The vendor's name | Fitted to the stage as it opens | `crates/openhero/src/flash/game_windows/` | The FOR SALE, BUY BACK and REPAIR pages of a vendor. |
| `openhero_save_game` | `SAVE GAME` | `768x728` | `crates/openhero/src/save_menu.rs` | Save slot creation and overwrite UI opened from the Escape menu `Save` button. |
| `openhero_load_game` | `LOAD GAME` | `768x728` | `crates/openhero/src/save_menu.rs` | Save slot browser opened from the Escape menu `Load` button or Character Select `LOAD` button. |
| `openhero_travel` | `SELECT MAP` | `860x620` | `crates/openhero/src/picker_dock.rs` | Searchable area picker for switching maps (`PickerDockState`). |
| `openhero_spawner` | `SPAWN NPC` | `920x680` | `crates/openhero/src/picker_dock.rs` | Searchable NPC spawner menu (`PickerDockState`). |

## Character sheet and inventory window

These two windows replace SWTOR's own character sheet and inventory movies. `sheet_ui::set_open` opens and closes them, and only one of them is open at a time. The character sheet also closes the Wardrobe, because both show the 3D preview.

- `layout.rs` holds every position in design units. One slot is 51 units wide and the next slot starts 60 units further. The body is 1550 by 790 units. A test compares the grid with SWTOR screenshots.
- `draw.rs` draws the windows with the shared SWTOR controls. The small icons come from SWTOR's atlases through `data/ui/sheet_icons.txt`. A piece written `WxH@n` is the movie's n-th region of that size, counted from 0.
- `data.rs` reads the ability tree and writes the tooltips and the Details list.
- `mod.rs` handles the mouse and the keyboard. It puts commands in `Overlay::local_commands` under the names SWTOR's movies use, so `drain_hud_commands` has one set of rules for both.
- A drag that leaves the window is carried by the HUD's own dragger, so an item can be dropped on another HUD window or on the world.

The rebuilt SWTOR windows listed in `game_windows::GAME_KEY_IDS` leave the keyboard to the game, unless a text box is being typed in. Other custom windows take the keyboard while they are open.

The ability records do not say which column of the tree an ability belongs in. `data::tree_places` infers the columns from a screenshot of the Vigilance tree.

## Escape menu, Abilities window and vendor window

`game_windows` replaces three more of SWTOR's movies. `game_windows::set_open` opens and closes the Escape menu and the Abilities window.

- The vendor window follows `VendorSession::open`. The trade opens the window. Closing the window with its button or with Escape ends the trade, and so does walking away.
- An item is bought with a right click or by dragging it to a bag slot. An item is sold with a right click in the bag or by dragging it onto the vendor window.
- An ability is used with a click, and it can be dragged to a quickbar.
- Every button of the Escape menu closes the menu, because Bevy UI is drawn over Flash and the menu would cover the window or question that opens.
- `game_windows::height` decides which rebuilt window is on top, and `on_top` decides which one gets the mouse. The window used last is on top, and the Escape menu is above all of them.
- `kit.rs` holds the text, line and tooltip pieces that these windows share with the character sheet.

SWTOR shows a pulldown for the disciplines, a filter for usable items, a box for guild repair funds and a Latest Update button. OpenHero has nothing behind them yet. The filter for usable items is left out, and the others are dimmed.

## Rebuilding a SWTOR window in Bevy

OpenHero runs most of SWTOR's windows as SWTOR's own Flash movies. Some of them cost more to keep working than to rebuild. This section says when to rebuild a window and how to do it. The character sheet, the inventory window, the Abilities window, the vendor window and the Escape menu were rebuilt this way.

### When to rebuild

Rebuild a window when at least one of these is true:

- The movie needs repairs from the host each time it opens, such as a missing title, a dead close button or a broken drag area.
- The movie is slow to open or to fill.
- OpenHero adds its own buttons or pages to the window, and must inject them into the movie.
- The window is mostly lists, icons, text and buttons, which Bevy UI draws well.

Keep a window in Flash when it works, or when most of it is animated artwork that would have to be redrawn. The quickbars are an example. The galaxy map keeps the movie's artwork but is drawn in Bevy ([GALAXY-MAP-SPEC.md](GALAXY-MAP-SPEC.md)).

### Before writing code

1. Look at the reference screenshots. Measure positions on them and write the measurements down as design units.
2. Trace the movie. Note every command it sends with its arguments, every callback it registers, every question it asks the game, and what a left click, a right click and a drag do. Do this before writing code that depends on the answers.
3. List every way the window opens and closes. Look at the key bindings, the menubar, the commands from the movies, the control bridge, Escape, the galaxy map and character select.
4. List what OpenHero already knows for the window and what it does not. SWTOR's buttons with nothing behind them stay visible but dimmed, and their tooltip says that OpenHero does not have them yet.

### Building the window

1. Give the window an `openhero_` menu ID. Add it to `BUILTIN_DOCKED_IDS` and `docked_shell_spec` in `custom_menus.rs`.
2. Pick the frame that SWTOR's own window has, from the table of window frames above.
3. Leave the frame, the title, the close button and the dragging to `window_frame.rs`. Draw everything inside the frame with the shared SWTOR controls. Match the sizes, the spacing and the text colours of SWTOR's window.
4. Keep every position in design units in one place, and scale them to the frame. Size the frame for the stage as it opens, so it fits at 1280 by 720 and grows on larger screens.
5. Send what the player does through `Overlay::local_commands`, under the command names SWTOR's movie uses. `drain_hud_commands` then has one set of rules for the movie and for the Bevy window. Do not write a second copy of a rule in the window.
6. Read what the window shows from OpenHero's own state, not from the movie.
7. Redraw only when something shown has changed.
8. Send every way of opening and closing the window through one function. Include the ways found in step 3 of the section before this one.
9. Hide the window's contents while `Overlay::modal_open` is true, and when the frame is not on the screen yet.
10. Decide whether the window takes the keyboard. Most of SWTOR's windows leave the movement keys to the game, except while a text box is in use. Add such a window to `game_windows::GAME_KEY_IDS`, which also gives it a place in the drawing order.

### Removing the old path

Stop opening the Flash movie, and remove the host code that only served it. This includes repairs, injected buttons and data sent only to that movie. Check first that no other movie reads the same data. Write down each old piece that stays and why it stays.

For Preferences, the Flash `PreferencesWindow` movie and the standalone `openhero_mod_manager` window are replaced by `openhero_preferences`. Two legacy option modules remain intentionally:

- `crates/input/src/options.rs` stays because the `OPENHERO_FLASH_HUD=0` fallback options screen still uses it.
- `crates/flash_hud/src/options.rs` stays because `OptionPageRegistry` is used by custom option page providers and by the Flash HUD option helpers and tests.

### Checking the result

- Test that the layout stays inside its frame at 1280 by 720, 1920 by 1080, 2560 by 1440 and 3840 by 2160.
- Test that every action sends the command and the arguments that the movie sends.
- Test that each way of opening and closing the window leaves the frame, the open flag and the Escape order in agreement.
- Run three to five real items or abilities from the game's files through the compiled engine, and compare the names, icons and numbers.
- Point `OPENHERO_SETTINGS` at a copy of the settings folder before running tests. Some tests write the default character's save.
- Ask the user whether they want to check the look themselves.
- List the gaps, the guesses and the parts of the old window that were not checked.

### Next window

The Mission Log is the next window to rebuild. It shows a list beside a page of text, and it is the last window of this kind that needs `reveal_loaded_panel_windows` and the start-up warm-up for its content.

## Shared SWTOR controls

`crates/openhero/src/flash/retail_ui/` has the controls that all the windows share.

### How they work

A window spawns ordinary Bevy nodes. A `RetailPart` on a node names the piece of SWTOR's art that the node shows. A `RetailControl` holds whether the control is selected or disabled. The systems in `dress.rs` put the picture behind the node and change it with the mouse. The window's own code never handles pictures.

The art is drawn once, with the loader and the renderer of the galaxy map. Every state of every control gets a place on one sheet. Large frames have a sheet of their own. Both sheets are made in the background while the program starts, so they are ready before the first window opens. The nodes then show pieces of the sheet. The glow of a control reaches beyond its node and does not change the layout.

Without the game's files a node keeps the plain colours of `ui_theme.rs`. Its size and place are the same.

### Which control to use

SWTOR has two generations of controls. A window should keep to one of them.

| Need | Older windows, such as Preferences | Newer windows, such as the character sheet |
| --- | --- | --- |
| Frame | `Standard`, `Dialog` | `DockedPanel`, `ModernWindow` |
| Button | `ButtonPlain` | `ButtonNotched`, `ButtonNotchedBig` |
| Confirm, destroy, pay | `ButtonPlain`, `ButtonRed` | `ButtonGold`, `ButtonRed`, `ButtonGreen` |
| Tabs | `TabBottom` | `TabTop` for the main tabs, `TabSub` inside the window |
| Lines | `DividerRow` between rows | `Divider` and `DividerFade` |
| Scroll bar | `ScrollTrack` and `ScrollThumb` | `ScrollTrackThin` and `ScrollThumbThin` |
| List row | `ListRow` | `ListRowWide` |

Both use the same checkboxes, radio buttons, sliders, dropdowns, text boxes, slots, tooltips and dividers. `ContentFrame` is the normal box for a group of controls.

### Rules

1. Use the functions in `widgets.rs`. They take a node from the caller, so the window decides the place and the size.
2. Put the window's own markers and its `MenuTarget` on the node that the function returns.
3. Change `RetailControl`, `RetailSlider` or `RetailScroll` to change what a control shows, and only when the value differs. Do not write background or border colours to a node with a `RetailPart`, because the systems remove them.
4. The picture is the first child of its node. Code that looks for a child has to use a marker.
5. Do not clip a control itself, or its glow is cut off. Clip the list around it.
6. A window that finds out itself what the mouse is over sets `RetailControl::pointer`. All others leave it empty.
7. Use the colours and sizes of `retail_ui`. Headings are amber (`HEADING`), text is light blue (`TEXT`), numbers that the player changes are yellow (`VALUE`), and item names use `quality_colour`.
8. Text has 14 design pixels, headings 16, titles 20, and tooltips 12.
9. A window that SWTOR does not have follows the most similar window that it does have.

### What is inferred

- SWTOR's newer controls play an animation when their state changes. OpenHero fades between the two pictures over the same time.
- Many of SWTOR's clips have no usable grid for stretching. The comments in `parts.rs` say where the fixed edges were chosen.
- The letters on buttons have the normal weight with a little extra space between them, as in pictures of the live game.

### What keeps the old theme

`ui_theme.rs` still draws character creation, the reply stick and the on-screen keyboard of the gamepad. It also gives the shared controls their plain colours while there is no art.

## Pointer and keyboard routing

In `crates/openhero/src/flash/input.rs`, `pointer` checks whether the cursor falls inside the Character Select play dock rect or any open docked window interior via `docks::modern_window_covers`. When the cursor is inside an active dock interior and no Ruffle drag is held (`!o.held`), `pointer` sends `Mouse::Leave` to Ruffle, sets `game.hud_pointer = true`, and returns early so Bevy handles clicks, hovers, and scroll wheels inside the panel. Over the Flash titlebar, `X` close button, and outer frame, `modern_window_covers` returns `false` so Ruffle handles dragging and closing.

## Custom menubar registry

Top-bar categories and dropdown entries are managed by `MenubarRegistry` and `MenubarConfig` in `crates/flash_hud/src/menubar.rs` and persisted to `menubar.txt` in the settings folder.

- Categories (`MenubarCategory`) include `Character`, `Content`, `Exploration`, `Social`, `Options`, and `Cartel`. Disabled categories are hidden and excluded from `as.Menubar.doLayout()`.
- Built-in `MenuBarPulldownOption` objects are snapshotted once on `as.Menubar` with their original `on*PulldownSelect` handler name (`__openhero_orig_handler`), so moving an item between categories preserves its original action.
- Custom items are registered at startup via `flash_hud::menubar::register_custom_item(id, label, default_category)`. When selected in the HUD, `ExternalInterface` emits `cmdOpenHeroMenubarSelect` with the item `id`, which `crates/openhero/src/flash/commands.rs` routes to built-in custom menus, `WindowRegistry::toggle`, or `onMenubarSelect`.

## Windows that flicker

A window that moves must not draw its content anew. The place of a window on the screen has small rounding errors, so a scale that is computed from it changes a little in every frame. Pass each such scale through `window_frame::steady` before you draw with it or put it into the value that decides whether the window is redrawn. Never put the place of the window into that value.

The kit gives new nodes their art before Bevy sorts the nodes from back to front. A system of your own that spawns nodes in `PostUpdate` must run before `UiSystems::Prepare` and before `UiSystems::Stack`. Otherwise its nodes lie behind everything else for one frame.

## Tabs need something to stand on

SWTOR's top tabs (`TabTop`, `TabVendor`, `TabSub`) have no lower edge. Place them so that their lower edge touches the upper edge of the panel whose page they choose. `TabBottom` hangs from a line in the same way. Use buttons for choices that change no page.

The mark of a checkbox is a plain square in SWTOR's colours, because SWTOR's own picture is too coarse. `widgets::checkbox` draws it, and `widgets::check_mark` draws it into a box that a window places itself.

## Two traps of Bevy's layout

- A text node must not have `min_width: Val::Px(0.0)` unless it also grows with `flex_grow`. Bevy takes the least width as the width, so the text disappears. Put the text inside a node with that setting instead.
- A stretched node with margins gets a width below zero while its window has no size yet, and Bevy stops the game for that. Give the node `min_width: Val::ZERO`, or use padding. A text node always uses padding.
