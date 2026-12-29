# Docked Bevy panels and custom menubar items

OpenHero runs Star Wars The Old Republic's Scaleform HUD inside Ruffle and renders the HUD as an image overlay (`OverlayNode`). Because Bevy owns the application window and Ruffle renders on its own thread, Bevy UI panels can dock onto rectangular regions of shipped Scaleform windows, or stand in window frames of their own. OpenHero's own windows use such frames: Bevy draws the frame, titlebar and close button from SWTOR's artwork, and Flash has no part in them. For custom Flash menus built from native CLIK widgets, see [FLASH-MENU-INJECTION-REFERENCE.md](FLASH-MENU-INJECTION-REFERENCE.md).

## Docking onto shipped Scaleform windows

Shipped Scaleform windows expose target rectangles through `PrefsDockState` in `third_party/ruffle/core/src/external.rs`. `HudThread` updates `PrefsDockState` on each tick, and `SharedHudGpuBridge` synchronizes `overlay.frame_dock` and `overlay.frame_size` with each rendered GPU frame so docked Bevy nodes never drift behind or ahead of the Scaleform texture during window drags or resizes.

1. `CharacterSelect` (`crates/openhero/src/flash/docks.rs::char_select_play_dock`) docks `RESUME` and `LOAD` buttons over `btnPlay` (`PrefsDockState::char_select_play_rect`), where `LOAD` opens the `openhero_load_game` window for the selected character.

The old `PreferencesWindow` overlays (`menubar_dock` and `issue_dock`) are removed because the Preferences window now runs in Bevy UI (`openhero_preferences`).

## Docking inside OpenHero's own window frames

These frames were once Flash windows. They are now Bevy UI, in `crates/openhero/src/flash/window_frame.rs`. `RustWindowFrames` holds the frames' open state, positions and drawing order. It draws the frame, the titlebar and the `X` close button from the bitmaps in SWTOR's `bwaui_lib_containers.gfx`, `bwaui_lib_buttons.gfx` and `bwaui_lib_icons.gfx`. It also handles dragging, and keeps each frame on the stage.

A tool describes its frame with a `RustFrameSpec`, usually from `docks::rust_frame_spec_at`, and docks a Bevy `Node` inside it. `custom_menus::sync_and_drain` keeps `RustWindowFrames` and `WindowRegistry` in agreement, so these windows share one Escape stack with SWTOR's own. A dragged window keeps its place while the game runs. The place is not saved between runs.

`docks::modern_window_dock_frac` reads the live window bounds from `RustWindowFrames` and subtracts four logical-pixel insets (`MODERN_WINDOW_INSET_LEFT = 18.0`, `MODERN_WINDOW_INSET_TOP = 62.0`, `MODERN_WINDOW_INSET_RIGHT = 26.0`, `MODERN_WINDOW_INSET_BOTTOM = 46.0`) to produce normalized screen fractions `[left, top, right, bottom]`.

`RustFrameChrome` has two kinds. `DockedPanel` is SWTOR's `window_small` frame, which its inventory window uses, with the dark content box switched off. The title is black on the blue header. `ModernWindow` is SWTOR's `window` frame. Both share the same outline, but `ModernWindow` lays a dark strip for tabs over the header. The character sheet uses `ModernWindow` without a title, as SWTOR's does, and has its own insets in `sheet_ui/layout.rs`.

Sizes in the table are for a 1080p stage at 100% HUD scale. `docks::panel_frame_size` grows or shrinks them with the stage and the HUD scale, and the frame always fits the stage.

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
- `draw.rs` draws the windows with the shared theme. The small icons come from SWTOR's atlases through `data/ui/sheet_icons.txt`. A piece written `WxH@n` is the movie's n-th region of that size, counted from 0.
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
- `RustWindowFrames::content_z_index` decides which window is on top, and `game_windows::on_top` decides which rebuilt window gets the mouse. The window used last is on top, and the Escape menu is above all of them.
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

Keep a window in Flash when it works, or when most of it is animated artwork that would have to be redrawn. The quickbars, the nameplates and the galaxy map are examples.

### Before writing code

1. Look at the reference screenshots. Measure positions on them and write the measurements down as design units.
2. Trace the movie. Note every command it sends with its arguments, every callback it registers, every question it asks the game, and what a left click, a right click and a drag do. Do this before writing code that depends on the answers.
3. List every way the window opens and closes. Look at the key bindings, the menubar, the commands from the movies, the control bridge, Escape, the galaxy map and character select.
4. List what OpenHero already knows for the window and what it does not. SWTOR's buttons with nothing behind them stay visible but dimmed, and their tooltip says that OpenHero does not have them yet.

### Building the window

1. Give the window an `openhero_` menu ID. Add it to `BUILTIN_DOCKED_IDS` and `rust_frame_spec` in `custom_menus.rs`.
2. Pick the frame. Use `DockedPanel`, which has the title in its blue header, for almost every window. Use `ModernWindow` without a title only when the window's main tabs stand in the header.
3. Leave the frame, the title, the close button and the dragging to `RustWindowFrames`. Draw everything inside the frame in plain Bevy UI with `ui_theme.rs`. Do not copy Flash outlines or button art inside the frame. Item icons, ability icons and small symbols still come from the game's files.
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

## Shared Bevy UI theme

Docked Bevy panels share a dark-navy glass theme defined in `crates/openhero/src/flash/ui_theme.rs` so they match SWTOR's window frames. The theme provides surface and border color constants, corner radius constants (`RADIUS_SM`, `RADIUS_MD`, `RADIUS_LG`), vertical and radial `BackgroundGradient` presets, `BoxShadow` glow helpers, `ButtonKind` color and gradient tables, and `text_font` helpers using the loaded `SWTOREuro` font (`GameUiFont`).

## Pointer and keyboard routing

In `crates/openhero/src/flash/input.rs`, `pointer` checks whether the cursor falls inside the Character Select play dock rect or any open window frame via `RustWindowFrames::covers_point_visible`. The tactical bars count too. When the cursor is over one of them and no Ruffle drag is held (`!o.held`), `pointer` sends `Mouse::Leave` to Ruffle, sets `game.hud_pointer = true`, and returns early so Bevy handles clicks, hovers, and scroll wheels. Over the titlebar and the `X` close button, `sync_rust_window_frames` does the dragging and closing. `modern_window_covers` tells a panel whether the cursor is over its inside.

## Custom menubar registry

Top-bar categories and dropdown entries are managed by `MenubarRegistry` and `MenubarConfig` in `crates/flash_hud/src/menubar.rs` and persisted to `menubar.txt` in the settings folder.

- Categories (`MenubarCategory`) include `Character`, `Content`, `Exploration`, `Social`, `Options`, `Cartel`, and OpenHero's own `Debug`. Disabled categories are hidden and excluded from `as.Menubar.doLayout()`.
- Built-in `MenuBarPulldownOption` objects are snapshotted once on `as.Menubar` with their original `on*PulldownSelect` handler name (`__openhero_orig_handler`), so moving an item between categories preserves its original action.
- OpenHero's own items, such as the Wardrobe and the `Debug` group, are in `MenubarRegistry::with_defaults`. Other custom items are registered at startup via `flash_hud::menubar::register_custom_item(id, label, default_category)`. When selected in the HUD, `ExternalInterface` emits `cmdOpenHeroMenubarSelect` with the item `id`, which `crates/openhero/src/flash/commands.rs` routes to built-in custom menus, `WindowRegistry::toggle`, or `onMenubarSelect`.
