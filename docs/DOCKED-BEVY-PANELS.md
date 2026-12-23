# Docked Bevy panels and custom menubar items

OpenHero runs Star Wars The Old Republic's Scaleform HUD inside Ruffle and renders the HUD as an image overlay (`OverlayNode`). Because Bevy owns the application window and Ruffle renders on its own thread, Bevy UI panels can dock onto rectangular regions of either shipped Scaleform windows or custom Flash window shells. This lets complex data-heavy tools use Bevy UI while the surrounding titlebar, close button, dragging, and Escape stack remain native Flash. For custom Flash menus built from native CLIK widgets, see [FLASH-MENU-INJECTION-REFERENCE.md](FLASH-MENU-INJECTION-REFERENCE.md).

## Docking onto shipped Scaleform windows

Shipped Scaleform windows expose target rectangles through `PrefsDockState` in `third_party/ruffle/core/src/external.rs`. `HudThread` updates `PrefsDockState` on each tick, and `SharedHudGpuBridge` synchronizes `overlay.frame_dock` and `overlay.frame_size` with each rendered GPU frame so docked Bevy nodes never drift behind or ahead of the Scaleform texture during window drags or resizes.

1. `PreferencesWindow` `OpenHero` -> `Menubar` (`crates/openhero/src/flash/menubar_ui.rs` and `crates/openhero/src/flash/docks.rs::menubar_dock`) docks the drag-and-drop menubar customizer over `mc_scrollListMask` (`PrefsDockState::rect` when `open` and `menubar_page_active` are `true`).
2. `PreferencesWindow` `OpenHero` -> `Testing` (`crates/openhero/src/flash/menubar_ui.rs` and `crates/openhero/src/flash/docks.rs::issue_dock`) docks the issue report button over `PrefsDockState::rect` when `open` and `testing_page_active` are `true`.
3. `CharacterSelect` (`crates/openhero/src/flash/docks.rs::char_select_play_dock`) docks `RESUME` and `LOAD` buttons over `btnPlay` (`PrefsDockState::char_select_play_rect`), where `LOAD` opens the `openhero_load_game` window for the selected character.

## Docking inside custom Flash window shells

Data-heavy OpenHero tools mount an empty-interior `WindowChrome::DockedPanel` shell via `docks::modern_window_shell_spec_at` in `crates/openhero/src/flash/docks.rs`, then dock a Bevy `Node` inside its glowing blue inner border. Flash owns the titlebar, drag hit area, `X` close button, bottom bezel, Escape-stack ordering, and drag position persistence (`Moved(x, y)`), while Bevy renders the interior list, grid, or preview widgets.

`docks::modern_window_dock_frac` reads the live window bounds from `HudThread::window_hit_rects()` and subtracts four logical-pixel insets (`MODERN_WINDOW_INSET_LEFT = 18.0`, `MODERN_WINDOW_INSET_TOP = 62.0`, `MODERN_WINDOW_INSET_RIGHT = 26.0`, `MODERN_WINDOW_INSET_BOTTOM = 46.0`) to produce normalized screen fractions `[left, top, right, bottom]`.

`DockedPanel` is SWTOR's `window_small` frame, which its inventory window uses, with the dark content box switched off. The title is black on the blue header. `ModernWindow` is SWTOR's `window` frame. Both share the same outline, but `ModernWindow` lays a dark strip for tabs over the header. The character sheet uses `ModernWindow` without a title, as SWTOR's does, and has its own insets in `sheet_ui/layout.rs`.

| Menu ID | Title | Shell size | Module | Notes |
| --- | --- | --- | --- | --- |
| `openhero_wardrobe` | `WARDROBE` | `1360x840` | `crates/openhero/src/flash/wardrobe_ui.rs` | Outfit slots, 3D preview, 5-column square style tiles with full-bleed icons and top-left uppercase titles, and garment dye controls. |
| `openhero_character` | None | Fitted to the stage as it opens | `crates/openhero/src/flash/sheet_ui/` | The GEAR, OUTFITTER, COMBAT STYLE, LOADOUTS and COMPANION tabs, with the inventory panel or the ability tree and ability list on the right. |
| `openhero_inventory` | `INVENTORY` | Fitted to the stage as it opens | `crates/openhero/src/flash/sheet_ui/` | The INVENTORY, MISSION ITEMS and CURRENCY panel alone. |
| `openhero_save_game` | `SAVE GAME` | `640x560` | `crates/openhero/src/save_menu.rs` | Save slot creation and overwrite UI opened from the Escape menu `Save` button. |
| `openhero_load_game` | `LOAD GAME` | `640x560` | `crates/openhero/src/save_menu.rs` | Save slot browser opened from the Escape menu `Load` button or Character Select `LOAD` button. |
| `openhero_travel` | `SELECT MAP` | `860x620` | `crates/openhero/src/picker_dock.rs` | Searchable area picker for switching maps (`PickerDockState`). |
| `openhero_spawner` | `SPAWN NPC` | `920x680` | `crates/openhero/src/picker_dock.rs` | Searchable NPC spawner menu (`PickerDockState`). |

## Character sheet and inventory window

These two windows replace SWTOR's own character sheet and inventory movies. `sheet_ui::set_open` opens and closes them, and only one of them is open at a time. The character sheet also closes the Wardrobe, because both show the 3D preview.

- `layout.rs` holds every position in design units. One slot is 51 units wide and the next slot starts 60 units further. The body is 1550 by 790 units. A test compares the grid with SWTOR screenshots.
- `draw.rs` draws the windows with the shared theme. The small icons come from SWTOR's atlases through `data/ui/sheet_icons.txt`. A piece written `WxH@n` is the movie's n-th region of that size, counted from 0.
- `data.rs` reads the ability tree and writes the tooltips and the Details list.
- `mod.rs` handles the mouse and the keyboard. It puts commands in `Overlay::local_commands` under the names SWTOR's movies use, so `drain_hud_commands` has one set of rules for both.
- A drag that leaves the window is carried by the HUD's own dragger, so an item can be dropped on another HUD window or on the world.

The character sheet and the inventory window leave the keyboard to the game, unless a text box is being typed in. Other custom windows take the keyboard while they are open.

The ability records do not say which column of the tree an ability belongs in. `data::tree_places` infers the columns from a screenshot of the Vigilance tree.

## Shared Bevy UI theme

Docked Bevy panels share a dark-navy glass theme defined in `crates/openhero/src/flash/ui_theme.rs` so they match SWTOR's window frames. The theme provides surface and border color constants, corner radius constants (`RADIUS_SM`, `RADIUS_MD`, `RADIUS_LG`), vertical and radial `BackgroundGradient` presets, `BoxShadow` glow helpers, `ButtonKind` color and gradient tables, and `text_font` helpers using the loaded `SWTOREuro` font (`GameUiFont`).

## Pointer and keyboard routing

In `crates/openhero/src/flash/input.rs`, `pointer` checks whether the cursor falls inside any active `PrefsDockState` dock rect or any open docked window interior via `docks::modern_window_covers`. When the cursor is inside an active dock interior and no Ruffle drag is held (`!o.held`), `pointer` sends `Mouse::Leave` to Ruffle, sets `game.hud_pointer = true`, and returns early so Bevy handles clicks, hovers, and scroll wheels inside the panel. Over the Flash titlebar, `X` close button, and outer frame, `modern_window_covers` returns `false` so Ruffle handles dragging and closing.

## Custom menubar registry

Top-bar categories and dropdown entries are managed by `MenubarRegistry` and `MenubarConfig` in `crates/flash_hud/src/menubar.rs` and persisted to `menubar.txt` in the settings folder.

- Categories (`MenubarCategory`) include `Character`, `Content`, `Exploration`, `Social`, `Options`, and `Cartel`. Disabled categories are hidden and excluded from `as.Menubar.doLayout()`.
- Built-in `MenuBarPulldownOption` objects are snapshotted once on `as.Menubar` with their original `on*PulldownSelect` handler name (`__openhero_orig_handler`), so moving an item between categories preserves its original action.
- Custom items are registered at startup via `flash_hud::menubar::register_custom_item(id, label, default_category)`. When selected in the HUD, `ExternalInterface` emits `cmdOpenHeroMenubarSelect` with the item `id`, which `crates/openhero/src/flash/commands.rs` routes to built-in custom menus, `WindowRegistry::toggle`, or `onMenubarSelect`.
