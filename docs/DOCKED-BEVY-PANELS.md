# Docked Bevy panels and custom menubar items

OpenHero runs Star Wars The Old Republic's Scaleform HUD inside Ruffle and renders the HUD as an image overlay (`OverlayNode`). Because Bevy owns the application window and Ruffle renders on its own thread, Bevy UI panels can dock onto rectangular regions of either shipped Scaleform windows or custom Flash `ModernWindow` shells. This lets complex data-heavy tools use Bevy UI while the surrounding titlebar, close button, dragging, and Escape stack remain native Flash. For custom Flash menus built from native CLIK widgets, see [FLASH-MENU-INJECTION-REFERENCE.md](FLASH-MENU-INJECTION-REFERENCE.md).

## Docking onto shipped Scaleform windows

Shipped Scaleform windows expose target rectangles through `PrefsDockState` in `third_party/ruffle/core/src/external.rs`. `HudThread` updates `PrefsDockState` on each tick, and `SharedHudGpuBridge` synchronizes `overlay.frame_dock` and `overlay.frame_size` with each rendered GPU frame so docked Bevy nodes never drift behind or ahead of the Scaleform texture during window drags or resizes.

1. `PreferencesWindow` `OpenHero` -> `Menubar` (`crates/openhero/src/flash/menubar_ui.rs` and `crates/openhero/src/flash/docks.rs::menubar_dock`) docks the drag-and-drop menubar customizer over `mc_scrollListMask` (`PrefsDockState::rect` when `open` and `menubar_page_active` are `true`).
2. `PreferencesWindow` `OpenHero` -> `Testing` (`crates/openhero/src/flash/menubar_ui.rs` and `crates/openhero/src/flash/docks.rs::issue_dock`) docks the issue report button over `PrefsDockState::rect` when `open` and `testing_page_active` are `true`.
3. `CharacterSheet` (`crates/openhero/src/flash/bevy_char_sheet.rs`) docks a Bevy 3D portrait `MaterialNode` (`PreviewPicture` with a softened silhouette edge in `crates/openhero/src/preview_picture.wgsl`) over `SWTORVirtualRoom`'s `container` bounds (`PrefsDockState::char_sheet_rect`), leaving Flash mouse drag-to-rotate and scroll-zoom active on `container`.
4. `CharacterSelect` (`crates/openhero/src/flash/docks.rs::char_select_play_dock`) docks `RESUME` and `LOAD` buttons over `btnPlay` (`PrefsDockState::char_select_play_rect`), where `LOAD` opens the `openhero_load_game` window for the selected character.

## Docking inside custom Flash `ModernWindow` shells

Data-heavy OpenHero tools mount an empty-interior `WindowChrome::ModernWindow` shell via `docks::modern_window_shell_spec_at` in `crates/openhero/src/flash/docks.rs`, then dock a Bevy `Node` inside its glowing blue inner border. Flash owns the titlebar, drag hit area, `X` close button, bottom bezel, Escape-stack ordering, and drag position persistence (`Moved(x, y)`), while Bevy renders the interior list, grid, or preview widgets.

`docks::modern_window_dock_frac` reads the live `ModernWindow` bounds from `HudThread::window_hit_rects()` and subtracts four logical-pixel insets (`MODERN_WINDOW_INSET_LEFT = 18.0`, `MODERN_WINDOW_INSET_TOP = 88.0`, `MODERN_WINDOW_INSET_RIGHT = 18.0`, `MODERN_WINDOW_INSET_BOTTOM = 58.0`) to produce normalized screen fractions `[left, top, right, bottom]`.

| Menu ID | Title | Shell size | Module | Notes |
| --- | --- | --- | --- | --- |
| `openhero_wardrobe` | `WARDROBE` | `1360x840` | `crates/openhero/src/flash/wardrobe_ui.rs` | Outfit slots, 3D preview, 5-column square style tiles with full-bleed icons and top-left uppercase titles, and garment dye controls. |
| `openhero_save_game` | `SAVE GAME` | `640x560` | `crates/openhero/src/save_menu.rs` | Save slot creation and overwrite UI opened from the Escape menu `Save` button. |
| `openhero_load_game` | `LOAD GAME` | `640x560` | `crates/openhero/src/save_menu.rs` | Save slot browser opened from the Escape menu `Load` button or Character Select `LOAD` button. |
| `openhero_travel` | `SELECT MAP` | `860x620` | `crates/openhero/src/picker_dock.rs` | Searchable area picker for switching maps (`PickerDockState`). |
| `openhero_spawner` | `SPAWN NPC` | `920x680` | `crates/openhero/src/picker_dock.rs` | Searchable NPC spawner menu (`PickerDockState`). |

## Shared Bevy UI theme

Docked Bevy panels share a dark-navy glass theme defined in `crates/openhero/src/flash/ui_theme.rs` so they match SWTOR's `ModernWindow` chrome. The theme provides surface and border color constants, corner radius constants (`RADIUS_SM`, `RADIUS_MD`, `RADIUS_LG`), vertical and radial `BackgroundGradient` presets, `BoxShadow` glow helpers, `ButtonKind` color and gradient tables, and `text_font` helpers using the loaded `SWTOREuro` font (`GameUiFont`).

## Pointer and keyboard routing

In `crates/openhero/src/flash/input.rs`, `pointer` checks whether the cursor falls inside any active `PrefsDockState` dock rect or any open `ModernWindow` interior via `docks::modern_window_covers`. When the cursor is inside an active dock interior and no Ruffle drag is held (`!o.held`), `pointer` sends `Mouse::Leave` to Ruffle, sets `game.hud_pointer = true`, and returns early so Bevy handles clicks, hovers, and scroll wheels inside the panel. Over the Flash titlebar, `X` close button, and outer frame, `modern_window_covers` returns `false` so Ruffle handles dragging and closing.

## Custom menubar registry

Top-bar categories and dropdown entries are managed by `MenubarRegistry` and `MenubarConfig` in `crates/flash_hud/src/menubar.rs` and persisted to `menubar.txt` in the settings folder.

- Categories (`MenubarCategory`) include `Character`, `Content`, `Exploration`, `Social`, `Options`, and `Cartel`. Disabled categories are hidden and excluded from `as.Menubar.doLayout()`.
- Built-in `MenuBarPulldownOption` objects are snapshotted once on `as.Menubar` with their original `on*PulldownSelect` handler name (`__openhero_orig_handler`), so moving an item between categories preserves its original action.
- Custom items are registered at startup via `flash_hud::menubar::register_custom_item(id, label, default_category)`. When selected in the HUD, `ExternalInterface` emits `cmdOpenHeroMenubarSelect` with the item `id`, which `crates/openhero/src/flash/commands.rs` routes to built-in custom menus, `WindowRegistry::toggle`, or `onMenubarSelect`.
