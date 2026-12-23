# Flash menu injection engineering reference

This document is the engineering reference and pitfall guide for OpenHero's custom Flash menu injection framework. It documents the implemented runtime pipeline, the Rust and `Value::Object` wire contracts, the preloader manifest, the verified Star Wars The Old Republic and Scaleform Common Lightweight Interface Kit (CLIK, Scaleform's ActionScript 2 UI component library) widget behaviors, the host integration rules, the modding and hot-reload interfaces, and the traps discovered during implementation and live testing. For the high-level architecture and full corpus widget catalog, see [FLASH-MENU-INJECTION-FRAMEWORK.md](FLASH-MENU-INJECTION-FRAMEWORK.md).

## End-to-end runtime pipeline

Every custom menu moves through a deterministic pipeline from its declarative definition to live rendering, event dispatch, patching, and disposal. The host never polls ActionScript inside `onEnterFrame`. Instead, commands flow down through `HudThread` and events flow back up through `ExternalInterface`.

```mermaid
flowchart TD
    Source["MenuSpec / .menu.txt / ModUiHost"] --> Registry["WindowRegistry (crates/openhero)"]
    Registry --> HudThread["HudThread bounded channel (4096)"]
    HudThread --> FlashHud["FlashHud on HUD worker thread"]
    FlashHud --> Overlay["GameData custom movie overlay"]
    Overlay --> Manifest["openhero_widget_manifest.swf (ImportAssets2)"]
    FlashHud --> Ensure["Player::ensure_custom_menu_host"]
    Ensure --> Mount["Player::mount_custom_menu"]
    Mount --> Stage["_root.openheroMenuHost.<menu_id>"]
    Stage --> Depth["as.UI.DepthManager and hit_rects"]
    Stage --> EI["ExternalInterface.call(cmdOpenHeroCustomEvent)"]
    EI --> Bridge["Bridge bounded queue (1024)"]
    Bridge --> HostEvents["HudThread::drain_custom_menu_events"]
    HostEvents --> Patch["MenuPatch -> Player::patch_custom_menu"]
    HostEvents --> Vis["set_custom_menu_visible / unmount_custom_menu"]
```

### Stage 1 Menu specification and registration

A custom menu starts as a `MenuSpec` struct constructed directly in Rust, parsed from a mod's `.menu.txt` file by `parse_menu_text`, or registered by a Lua or WebAssembly mod through `ModUiHost::register_menu`. The host registers the specification in `WindowRegistry::register_custom_menu`, which records its initial `CustomMenuState::Registered` state, its `close_on_escape` flag, and whether the window frees the mouse cursor in action camera mode.

### Stage 2 Command queueing on HudThread

When a player opens a menu (for example through a menubar click or Escape menu button), `WindowRegistry::toggle` sends `Command::OpenCustomMenu(MenuSpec)` over `HudThread`'s bounded `sync_channel` (capacity 4,096 commands). `HudThread::try_send_command` uses non-blocking `try_send` so a busy HUD worker thread never stalls the Bevy game loop.

### Stage 3 Readiness gating and GameData asset overlay

The HUD worker thread passes the specification to `FlashHud::open_custom_menu`. First, `FlashHud` calls `MenuSpec::validate()`. That validator enforces ASCII `[A-Za-z0-9_-]` identifiers for menu and widget IDs (`is_valid_avm1_id`), rejects non-positive sizes, rejects out-of-range anchor alignments, rejects duplicate widget IDs, rejects non-finite numeric fields, rejects `..` path traversal in `IconSlot.image_url`, `Viewport.image_url`, and `ScrollingList` row icons (`has_path_traversal`), requires `IconSlot.alpha` to stay within `0.0..=100.0`, and requires positive `cols` and `rows` on `ColorGrid`. Second, if `FlashHud` has not yet reached `Stage::Ready`, it pushes `QueuedCommand::OpenCustomMenu(spec)` into `FlashHud::queued` and replays it once `ui_hud.swf` finishes settling.

During `FlashHud` startup, the host builds `openhero_widget_manifest.swf` in memory with `build_widget_manifest_swf()` and registers it on `GameData` via `register_custom_movie("openhero_widget_manifest.swf", ...)`. When Ruffle's `NullNavigatorBackend` resolves any local movie request, it checks `GameData`'s custom movie overlay map first, then checks loose mod overrides in `tor_vfs::Install`, and finally reads `/resources/gfx/gfx_production/<stem>.gfx` from the game archives.

### Stage 4 Manifest preloading via ensure_custom_menu_host

Before mounting the first custom menu in a session (`custom_menu_host_preloaded == false`), `FlashHud::open_custom_menu_now` runs a readiness loop of up to 16 iterations. In each iteration it calls `Player::ensure_custom_menu_host("openhero_widget_manifest.swf")`, which creates `_root.openheroMenuHost` if it does not exist, creates a child clip named `manifest`, constructs a `MovieClipLoader`, attaches an `onLoadInit` listener that sets `_root.openheroMenuHost.__ohManifestLoaded = true`, attaches an `onLoadError` listener (`manifest_on_load_error`) that clears `__ohManifestLoading` so preloading can recover on retry, and invokes `loadClip`. Because `loadClip` queues an asynchronous fetch on Ruffle's `NullExecutor`, `open_custom_menu_now` drops the `Player` lock, runs `self.executor.run()`, ticks `player.tick(16 ms)`, and runs `self.executor.run()` again until `ensure_custom_menu_host` returns `true`. Once loaded, every `ImportAssets2` library in the manifest is registered in Ruffle's `Library`. If `ensure_custom_menu_host` still returns `false` after 16 iterations, `open_custom_menu_now` logs an error and returns early instead of mounting an empty shell.

### Stage 5 Mounting the display tree in mount_custom_menu

After the manifest is ready, `FlashHud` converts `MenuSpec` into a `ruffle_core::external::Value::Object` and calls `Player::mount_custom_menu`. Inside `UpdateContext`, `mount_custom_menu` performs six operations in order.

1. It unmounts any existing instance with the same `menu_id` so remounting is idempotent.
2. It computes the top-left stage coordinates from the 9-position compass anchor and clamps the window inside `(stage_w - width, stage_h - height)`.
3. It creates `_root.openheroMenuHost.<menu_id>` and tags it with `__ohCustomWindow = true`, `__ohMenuId`, `__ohCloseOnEscape`, `__ohWidth`, `__ohHeight`, `_x`, and `_y`. The `__ohCustomWindow` flag tells `reveal_loaded_panel_windows` and `fix_stretched_edit_texts` to leave custom windows untouched.
4. If `modal` is `true`, it attaches `disabled` from `bwaui_modalblocker_window.swf` as `__ohModalBlocker` stretched across the full stage with `useHandCursor = false` and a no-op `onPress` handler.
5. It creates an invisible vector clip named `__ohHitCatcher` filled with `beginFill(0, 0)` over `(0, 0, width, height)` with `useHandCursor = false` and a no-op `onPress` handler. This guarantees that `mouse_hits_stage()` returns `true` over the entire window background and never leaks clicks to the 3D camera.
6. It calls `mount_chrome` to attach the window shell as `__ohChrome`, then creates `__ohContent` and mounts all child widgets inside it. Every non-`Dropdown` child is mounted in the first pass and every `Dropdown` child is mounted in the second pass so dropdown popups always sit above sibling lists and grids. Each attached widget clip is registered in `ExternalInterface::custom_menu_widgets` under `(menu_id, widget_id)` for O(1) patching.

### Stage 6 DepthManager registration and lock-free hit_rects

At the end of `mount_custom_menu`, the builder calls `as.UI.DepthManager.getDepthManager().addComponent(menu_clip, 1, 0)` and returns the window's logical stage bounds `[x_min, y_min, x_max, y_max]`. `FlashHud` inserts those bounds into `custom_menu_rects` and `HudThread` immediately publishes an updated `Arc<Vec<WindowHitRect>>` into `hit_rects`. When `FlashHud::visible_window_rects` builds the published list, it deduplicates rectangles by `name`, preferring the live `visible_world_bounds` emitted by `Player::visible_window_rects` and keeping `custom_menu_rects` entries only as a fallback. That deduplication prevents a dragged menu from leaving a stale pre-drag rectangle in `hit_rects`. On the Bevy main thread, `input::pointer` reads `hit_rects` via `HudThread::hit_test_rects` (a ~5 ns `Arc::clone`) instead of blocking on a synchronous `hits_stage()` round-trip.

### Stage 7 Event emission and Bridge routing

When a player interacts with a mounted widget, its native AVM1 listener calls `flash.external.ExternalInterface.call("cmdOpenHeroCustomEvent", menu_id, widget_id, event_kind, payload)`. If a button declares a `sound`, the listener also calls `ExternalInterface.call("cmdPlaySound", sound)`.

Inside `Bridge::answer_call`, `"cmdOpenHeroCustomEvent"` is intercepted immediately before the generic command table or item/ability lookups. `Bridge::push_custom_menu_event` parses the four arguments into a `CustomMenuEvent` and pushes it onto `custom_menu_events`, a bounded `VecDeque` capped at `MAX_CUSTOM_MENU_EVENTS` (1,024). If the queue is full, the oldest event is dropped and a warning is logged on the first drop and every 1,024 drops thereafter. After each tick on the HUD thread, `HudThread` moves drained events into `custom_events_outbox`, which is also bounded at 1,024 entries (dropping the oldest entry on overflow) for the Bevy host to consume via `HudThread::drain_custom_menu_events()`.

### Stage 8 Incremental patching, hiding, and unmounting

When host state changes in response to an event, the host sends `Vec<MenuPatch>` through `HudThread::patch_custom_menu`. Inside `UpdateContext`, `patch_custom_menu` looks up each `(menu_id, widget_id)` in `ExternalInterface::custom_menu_widgets` in O(1) time, mutates the target clip's properties, and calls `invalidateData()` or `invalidate()` so CLIK redraws on the next frame.

Closing a menu normally hides it rather than destroying it. Before hiding or unmounting a menu, `set_custom_menu_visible(menu_id, false)` and `unmount_custom_menu(menu_id)` close any open `Dropdown` widget (`isOpen == true`) by calling `close()`, call `stopDrag()` on the menu clip, and call `clear_menu_focus`, which checks `is_descendant_or_self` so it clears `Selection.setFocus(null)` and emits `ExternalInterface.call("cmdSetFocus", false)` only when focus is inside the menu. `set_custom_menu_visible(menu_id, false)` then sets `_visible = false` and `visible = false`, stashes any own `onEnterFrame` handlers across the subtree into `__ohSavedOnEnterFrame` before deleting `onEnterFrame` so hidden menus cost zero tick and render time, and removes the menu's rectangle from `custom_menu_rects` and `hit_rects`. When `set_custom_menu_visible(menu_id, true)` shows the menu again, it restores `__ohSavedOnEnterFrame` back onto `onEnterFrame` so sub-SWFs with persistent `onEnterFrame` loops resume cleanly.

Unmounting a menu with `unmount_custom_menu(menu_id)` closes open `Dropdown` widgets first, calls `cleanup_mouse_listeners` so `Mouse` wheel listeners do not leak, disposes any `img://rtt_*` `BitmapData` instances owned by the clip or its descendants (`dispose_rtt_bitmaps_for_clip`), removes the clip from `as.UI.DepthManager`, calls `removeMovieClip()`, removes all widget entries for `menu_id` from `ExternalInterface::custom_menu_widgets`, and removes the hit rectangle.

## Rust API and `Value::Object` wire contract

The Rust API lives in `crates/flash_hud/src/custom_menu.rs`, while `third_party/ruffle/core/src/custom_menu.rs` consumes only `ruffle_core::external::Value` so `ruffle_core` needs no extra crate dependencies.

### Top-level specification types

`MenuSpec` declares one complete window and serializes into a `Value::Object` via `MenuSpec::to_external_value()`.

| Rust field | Rust type | Wire key | Wire type | Default in `ruffle_core` |
| --- | --- | --- | --- | --- |
| `id` | `String` | `"id"` | `String` | Required (non-empty) |
| `title` | `String` | `"title"` | `String` | `""` |
| `chrome` | `WindowChrome` | `"chrome"` | `String` | `"ModernWindow"` |
| `chrome` (`DialogShell(k)`) | `DialogKind` | `"dialog_kind"` | `String` | `"Default"` |
| `size[0]` | `f32` | `"width"` | `Number` | `400.0` (clamped `>= 32.0`) |
| `size[1]` | `f32` | `"height"` | `Number` | `300.0` (clamped `>= 32.0`) |
| `anchor` | `MenuAnchor` | `"anchor"` | `Object` | Centered `(9, 0, 0)` |
| `draggable` | `bool` | `"draggable"` | `Bool` | `true` |
| `modal` | `bool` | `"modal"` | `Bool` | `false` |
| `close_on_escape` | `bool` | `"close_on_escape"` | `Bool` | `true` |
| `cache_static_chrome` | `bool` | `"cache_static_chrome"` | `Bool` | `true` |
| `children` | `Vec<WidgetSpec>` | `"children"` | `List` | `[]` |

`WindowChrome` has six variants.

| Variant | Wire `"chrome"` string | Attached SWF symbol | Source SWF |
| --- | --- | --- | --- |
| `StandardFrame` | `"StandardFrame"` | `StandardWindowFrame` | `bwaui_standard_window.swf` |
| `ModernWindow` | `"ModernWindow"` | `window` | `bwaui_lib_containers.swf` |
| `ModernSmallWindow` | `"ModernSmallWindow"` | `window_small` | `bwaui_lib_containers.swf` |
| `DialogShell(DialogKind)` | `"DialogShell"` | See `DialogKind` table below | `bwaui_dialog.swf` |
| `BlankPanel` | `"BlankPanel"` | `window` | `bwaui_lib_containers.swf` |
| `Borderless` | `"Borderless"` | None (hit-catcher only) | None |

`DialogKind` has eight variants: `DefaultDialog` (`"Default"` -> `DefaultDialog`), `ErrorDialog` (`"Error"` -> `ErrorDialog`), `InputDialog` (`"Input"` -> `InputDialog`), `DualInputDialog` (`"DualInput"` -> `DualInputDialog`), `TextAreaDialog` (`"TextArea"` -> `TextAreaDialog`), `CheckboxDialog` (`"Checkbox"` -> `CheckboxDialog`), `ListDialog` (`"List"` -> `ListDialog`), and `ButtonListDialog` (`"ButtonList"` -> `ButtonListDialog`).

`MenuAnchor` uses the 9-position `GUIProfileManager` alignment codes (`1` top-left, `2` top-center, `3` top-right, `4` mid-left, `5` or `9` center, `6` mid-right, `7` bottom-left, `8` bottom-center) plus logical pixel offsets `(x, y)` and `anchor_type` (`ANCHOR_TYPE_EDGE = 2`). Its wire object contains `"align"`, `"offset_x"`, `"offset_y"`, and `"anchor_type"`.

`Rect` stores logical stage coordinates `(x, y, w, h)` relative to the parent container (`__ohContent` or a parent `Container`). On every `WidgetSpec` wire object, `Rect` is flattened into top-level keys `"x"`, `"y"`, `"width"`, and `"height"`.

### All 18 `WidgetSpec` variants

Every `WidgetSpec` wire object includes `"id"`, `"kind"`, `"x"`, `"y"`, `"width"`, and `"height"`, plus variant-specific fields.

| Variant | Wire `"kind"` | Extra wire fields | Event(s) emitted |
| --- | --- | --- | --- |
| `Label` | `"Label"` | `"text"` (`String`), `"style"` (`"Header"`, `"HeaderSmall"`, `"Body"`, `"BodySmall"`, `"Money"`) | None |
| `Button` | `"Button"` | `"label"` (`String`), `"skin"` (`"NotchedPrimary"`, `"NotchedDefault"`, `"NotchedGold"`, `"Standard"`, `"Accept"`, `"Decline"`, `"Delete"`, `"Green"`, `"Red"`, `"Small"`), `"sound"` (`String` or `Null`) | `Click` (`Null`) |
| `Checkbox` | `"Checkbox"` | `"label"` (`String`), `"checked"` (`Bool`) | `Change` (`Bool` `selected`) |
| `RadioGroup` | `"RadioGroup"` | `"options"` (`List<String>`), `"selected"` (`Number`) | `Change` (`Number` option index) |
| `Slider` | `"Slider"` | `"min"`, `"max"`, `"step"`, `"value"` (`Number`) | `Change` (`Number` value), `Release` (`Null`) |
| `Dropdown` | `"Dropdown"` | `"items"` (`List<String>`), `"selected"` (`Number`) | `Change` (`Number` `selectedIndex`) |
| `TextInput` | `"TextInput"` | `"text"` (`String`), `"placeholder"` (`String`), `"max_chars"` (`Number`) | `Change` (`String`), `Submit` (`String`) |
| `SearchBar` | `"SearchBar"` | `"query"` (`String`) | `Change` (`String`), `Submit` (`String`) |
| `TabBar` | `"TabBar"` | `"tabs"` (`List<String>`), `"active"` (`Number`) | `TabSelect` (`Number` `selectedIndex`) |
| `ScrollingList` | `"ScrollingList"` | `"rows"` (`List<ListRow>`), `"item_renderer"` (`String`) | `RowSelect` (`Number` row index), `RowDoubleClick` (`Number` row index) |
| `GridView` | `"GridView"` | `"columns"` (`List<GridColumn>`), `"rows"` (`List<List<String>>`) | `RowSelect` (`arg0`), `RowDoubleClick` (`arg0`) |
| `ProgressBar` | `"ProgressBar"` | `"skin"` (`"Hueable"`, `"Health"`, `"Cast"`, `"Xp"`, `"Green"`, `"Gold"`), `"fraction"` (`Number`), `"tint_rgb"` (`Number` or `Null`) | None |
| `IconSlot` | `"IconSlot"` | `"image_url"` (`String`), `"quality"` (`Number`), `"count"` (`Number`), `"clickable"` (`Bool`), `"label"` (`String`), `"selected"` (`Bool`), `"alpha"` (`Number` or `Null`) | `Click` (`Null` when `clickable` is `true`) |
| `Divider` | `"Divider"` | `"style"` (`"Solid"`, `"Dashed"`, `"Fade"`, `"FadeBoth"`, `"Bracket"`, `"Double"`) | None |
| `Container` | `"Container"` | `"visible"` (`Bool`), `"wheel_events"` (`Bool`), `"children"` (`List<WidgetSpec>`) | `Wheel` (`Number` delta when `wheel_events` is `true`) |
| `Viewport` | `"Viewport"` | `"image_url"` (`String`) | `Drag` (`Object` `{ dx, dy }`), `Release` (`Null`), `Wheel` (`Number` delta) |
| `ColorSwatch` | `"ColorSwatch"` | `"rgb"` (`Number`), `"selected"` (`Bool`), `"clickable"` (`Bool`) | `Click` (`Null` when `clickable` is `true`) |
| `ColorGrid` | `"ColorGrid"` | `"cols"` (`Number`), `"rows"` (`Number`), `"colors"` (`List<Number>`), `"selected"` (`Number` or `Null`) | `RowSelect` (`Number` cell index) |

`ListRow` serializes to an object with `"id"`, `"label"`, `"sublabel"`, `"icon"`, `"enabled"`, and `"checked"`. `GridColumn` serializes to an object with `"key"`, `"title"`, and `"width"`.

### All 15 `MenuPatch` variants

`patches_to_external_value(&[MenuPatch])` encodes a slice of patches into a `Value::List` of objects. Every patch object carries `"kind"` and `"widget_id"`.

| Variant | Wire `"kind"` | Extra wire fields | AVM1 mutation performed |
| --- | --- | --- | --- |
| `SetText` | `"SetText"` | `"text"` (`String`) | Sets `textInput.text` (if present) or `text`, `label`, `textField.text`, calls `setText()`, `setLabel()`, and `invalidate()`. |
| `SetChecked` | `"SetChecked"` | `"checked"` (`Bool`) | Sets `selected`, calls `setIsSelected()`, and calls `invalidate()`. |
| `SetValue` | `"SetValue"` | `"value"` (`Number`) | Sets `value` and `selectedIndex`, syncs `label` and `textField.text` from `dataProvider[value]` when a `dataProvider` exists, calls `invalidateData()`, `setCurrentValue()`, and `invalidate()`. |
| `SetRows` | `"SetRows"` | `"rows"` (`List<ListRow>`) | Rebuilds `dataProvider` array, calls `setData()`, `invalidateData()`, and `invalidate()`. |
| `SetVisible` | `"SetVisible"` | `"visible"` (`Bool`) | Sets `_visible` and `visible`. |
| `SetEnabled` | `"SetEnabled"` | `"enabled"` (`Bool`) | Sets `disabled = !enabled`, `enabled`, calls `setIsDisabled()`, `setEnabled()`, and `invalidate()`. |
| `SetImage` | `"SetImage"` | `"image_url"` (`String`) | Calls `setSlotIcon(image_url)` and `mc_icon.loadMovie(image_url)`. |
| `SetProgress` | `"SetProgress"` | `"fraction"` (`Number`), `"tint_rgb"` (`Number` or `Null`) | Sets `value`, scales `mc_bar._xscale = fraction * 100`, and applies `ColorTransform` RGB multiply tint. |
| `SetColor` | `"SetColor"` | `"rgb"` (`Number`), `"selected"` (`Bool` or `Null`) | Redraws a `ColorSwatch` clip (`draw_color_swatch`) with the new RGB color and selection border. |
| `SetColors` | `"SetColors"` | `"colors"` (`List<Number>`), `"selected"` (`Number` or `Null`) | Redraws a `ColorGrid` clip (`draw_color_grid`) with the new color palette and selected index. |
| `SetTextColor` | `"SetTextColor"` | `"rgb"` (`Number`) | Updates `textColor` on the widget and its child `textField` masked to 24-bit RGB. |
| `SetAlpha` | `"SetAlpha"` | `"alpha"` (`Number`) | Clamps `alpha` to `0.0..=100.0` and writes `_alpha`. |
| `SetSelected` | `"SetSelected"` | `"selected"` (`Bool`) | Sets `selected`, calls `setIsSelected()`, redraws a `ColorSwatch` or calls `update_selection_border`, and calls `invalidate()`. |
| `SetQuality` | `"SetQuality"` | `"quality"` (`Number`) | Sets `quality`, calls `setQuality()`, and calls `invalidate()`. |
| `SetFocus` | `"SetFocus"` | None | Resolves `textInput` or `textField` (falling back to the widget) and calls `Selection.setFocus(target)`. |

### Event and lifecycle types

`CustomMenuEvent` holds `menu_id: String`, `widget_id: String`, `kind: CustomMenuEventKind`, and `payload: Value`. `CustomMenuEventKind` maps wire strings to typed variants: `"click"` -> `Click`, `"change"` -> `Change`, `"submit"` -> `Submit`, `"tab_select"` -> `TabSelect`, `"row_select"` -> `RowSelect`, `"row_double_click"` -> `RowDoubleClick`, `"close"` -> `Close`, `"moved"` -> `Moved`, `"drag"` -> `Drag`, `"wheel"` -> `Wheel`, `"release"` -> `Release`, and any other string -> `Custom(String)`.

`CustomMenuState` tracks a menu's lifecycle in `WindowRegistry` across five explicit states: `Registered`, `Preloaded`, `Mounted`, `Hidden`, and `Disposed`.

### Player, FlashHud, and HudThread methods

The three layers expose matching method sets for custom menu lifecycle and asset overlays.

| Layer | Methods |
| --- | --- |
| `ruffle_core::Player` | `ensure_custom_menu_host(&mut self, manifest_url: &str) -> bool`, `mount_custom_menu(&mut self, spec: Value) -> Result<[f32; 4], String>`, `patch_custom_menu(&mut self, menu_id: &str, patches: Value) -> usize`, `set_custom_menu_visible(&mut self, menu_id: &str, visible: bool) -> Option<[f32; 4]>`, `unmount_custom_menu(&mut self, menu_id: &str) -> bool`, `inject_game_options_buttons(&mut self, buttons: &[(String, String)]) -> bool` |
| `flash_hud::FlashHud` | `open_custom_menu(&mut self, spec: MenuSpec)`, `patch_custom_menu(&mut self, menu_id: &str, patches: Vec<MenuPatch>)`, `set_custom_menu_visible(&mut self, menu_id: &str, visible: bool)`, `unmount_custom_menu(&mut self, menu_id: &str)`, `register_custom_movie(&self, name: &str, bytes: Arc<Vec<u8>>)`, `unregister_custom_movie(&self, name: &str)`, `register_custom_asset(&self, path: &str, bytes: Arc<Vec<u8>>)`, `unregister_custom_asset(&self, path: &str)`, `set_escape_menu_buttons(&mut self, buttons: Vec<(String, String)>)`, `drain_custom_menu_events(&mut self) -> Vec<CustomMenuEvent>`, `visible_window_rects(&mut self) -> Vec<WindowHitRect>` |
| `flash_hud::HudThread` | Non-blocking command wrappers for all of the above (`open_custom_menu`, `patch_custom_menu`, `set_custom_menu_visible`, `unmount_custom_menu`, `register_custom_movie`, `unregister_custom_movie`, `register_custom_asset`, `unregister_custom_asset`, `set_escape_menu_buttons`), plus `drain_custom_menu_events(&self) -> Vec<CustomMenuEvent>`, `window_hit_rects(&self) -> Arc<Vec<WindowHitRect>>`, and `hit_test_rects(&self, x: LogicalPx, y: LogicalPx) -> bool` |

## Manifest SWF preloader

`crates/flash_hud/src/manifest_swf.rs` generates a minimal, uncompressed SWF version 11 file named `openhero_widget_manifest.swf` at runtime with zero external build tools.

### Binary structure

`build_widget_manifest_swf()` emits the following exact SWF byte layout.

1. An 8-byte header with signature `FWS`, version byte `11`, and a 32-bit little-endian total file length.
2. A 9-byte `RECT` encoding a 550 by 400 pixel stage (`0, 11000, 0, 8000` twips using 15-bit signed fields).
3. A 2-byte `FrameRate` of `30.0` fps (`8.8` fixed point) and a 2-byte `FrameCount` of `1`.
4. Tag `69` (`FileAttributes`) with four zero bytes declaring a local-only AVM1 movie.
5. Tag `9` (`SetBackgroundColor`) set to black (`0, 0, 0`).
6. One Tag `71` (`ImportAssets2`) per entry in `MANIFEST_IMPORTS`. Each tag carries the null-terminated library filename, reserved bytes `1` and `0` (required for SWF 8 and above), a 16-bit symbol count, and each symbol's sequential character ID paired with its null-terminated export name.
7. Tag `1` (`ShowFrame`) and Tag `0` (`End`).

### Complete `MANIFEST_IMPORTS` table

Every SWF in `MANIFEST_IMPORTS` is verified to exist in `/resources/gfx/gfx_production/<stem>.gfx` in the live `.tor` archives.

| SWF library | Imported exported symbols |
| --- | --- |
| `bwaui_lib_containers.swf` | `window`, `window_small`, `hr`, `hrx2`, `hrDashed`, `hrFade`, `hrFadeBoth`, `hrBracket`, `gridDivider` |
| `bwaui_standard_window.swf` | `StandardWindowFrame`, `StandardContentFrame`, `common_dialog_window` |
| `bwaui_dialog.swf` | `DefaultDialog`, `ErrorDialog`, `InputDialog`, `DualInputDialog`, `TextAreaDialog`, `CheckboxDialog`, `ListDialog`, `ButtonListDialog` |
| `bwaui_lib_buttons.swf` | `btn_notched`, `btn_notched_big`, `btn_notched_big_gold_DL`, `btn_small`, `xButtonClose`, `checkbox`, `checkbox_label` |
| `bwaui_buttons.swf` | `ButtonWithText`, `ButtonWithTextAccept`, `ButtonWithTextDecline`, `ButtonWithTextDelete`, `ButtonWithTextGreen`, `ButtonWithTextRed`, `smallButtonClose` |
| `RadioButton.swf` | `RadioButton` |
| `bwaui_slider.swf` | `Slider` |
| `bwaui_lib_lists.swf` | `dropDownMenu`, `dropDownMenuWithLabel`, `dropDownList`, `dropDownItemRenderer`, `ScrollingList`, `scrollBarMed`, `longListItem`, `OldListItemRenderer` |
| `bwaui_pulldown.swf` | `Pulldown` |
| `bwaui_lib_textboxes.swf` | `TextInput` |
| `bwaui_library_components.swf` | `search` |
| `bwaui_lib_icons.swf` | `divider` |
| `bwaui_tabs.swf` | `Tabs`, `TopTabs` |
| `ButtonBar.swf` | `ButtonBar` |
| `bwaui_gridview.swf` | `GridView` |
| `bwaui_bars.swf` | `hueable`, `health`, `cast`, `xp`, `greenLabeled`, `blueLabeled` |
| `bwaui_lib_bars.swf` | `solidGreenFull`, `goldbar` |
| `bwaui_slot.swf` | `ConversionSlot`, `IconSlot` |
| `bwaui_modalblocker_window.swf` | `disabled` |

### Serving and pumping the manifest

`FlashHud::new_with_game` and `FlashHud::reopen_root_with_game` both call `game.register_custom_movie("openhero_widget_manifest.swf", Arc::new(build_widget_manifest_swf()))` before the root movie starts. When `open_custom_menu_now` calls `player.ensure_custom_menu_host("openhero_widget_manifest.swf")`, `MovieClipLoader.loadClip` does not complete synchronously inside that single call because Ruffle fetches the movie through an async future on `NullExecutor`. Pumping `self.executor.run()`, `player.tick(16 ms)`, and `self.executor.run()` in a loop lets Ruffle resolve the custom movie overlay, parse all 19 `ImportAssets2` tags, register every symbol in the shared `Library`, and fire `onLoadInit`. If `mount_custom_menu` ran before that pump completed, every `attachMovie` call would return `undefined`.

## Verified SWTOR and CLIK widget mechanics

The table and per-widget notes below record the exact runtime contracts verified against `hud_dump/` disassembly and live `.tor` archive tests.

### General CLIK initialization timing rule

Most modern SWTOR widgets inherit from `scaleform_as2.gfx.core.UIComponent`. Immediately after `attachMovie` returns inside `mount_custom_menu`, the new clip's `onLoad` and `configUI()` have not run yet, so `this.initialized` is `false`. Several CLIK setters (`Window.__set__title`, `SWTORDropdownMenu.invalidateData`, and `UIComponent` label updates) skip visual updates when `initialized == false`. Therefore, `MenuBuilder` sets both the high-level CLIK properties (`title`, `label`, `selected`, `dataProvider`, `selectedIndex`) and the underlying child clips (`textField.text`, `content.textField.text`, `textInput.text`) directly during mount so the first rendered frame is immediately populated and subsequent `configUI()` passes preserve those values.

### Visual-center row alignment

Shipped SWTOR symbols have different internal registration offsets and native heights, so placing a `Dropdown`, a `SearchBar`, and a `Checkbox` at the same `rect.y` and `rect.height` does not align their rendered artwork by default. After attaching and sizing any single-row widget (`Button`, `Checkbox`, `Dropdown`, `TextInput`, `SearchBar`, `Slider`, `ProgressBar`, `Label`, or `Divider`), `MenuBuilder` measures the clip's actual rendered vertical bounds (`y_min` and `y_max`) in parent space via `local_bounds`. `MenuBuilder` computes the target vertical center as `rect_y + rect_h * 0.5` and the actual visual center as `(y_min + y_max) * 0.5`. When `y_max > y_min`, `MenuBuilder` shifts `_y` by `target_cy - actual_cy`, clamped to `-16.0..=16.0` pixels. Multi-row and container widgets (`ScrollingList`, `GridView`, `TabBar`, `RadioGroup`, `Container`, and `IconSlot`) are not shifted. For `Dropdown`, `MenuBuilder` calls `style_and_raise_dropdown_popup` after visual-center alignment so the popup list opens flush at `d._y + btn_h`.

### Scaleform `TextField.verticalAlign` and `verticalAutoSize`

Ruffle's AVM1 `TextField` implementation supports Scaleform's `verticalAlign` and `verticalAutoSize` properties on `TextField.prototype`. Assigning `verticalAlign` matches `"top"`, `"center"`, `"bottom"`, and `"none"` case-insensitively and maps `"none"` to `"top"`, while reading `verticalAlign` returns `"top"`, `"center"`, or `"bottom"`. Assigning `verticalAutoSize` matches `"none"`, `"top"`, `"center"`, and `"bottom"` case-insensitively, and reading `verticalAutoSize` returns `"none"`, `"top"`, `"center"`, or `"bottom"`. When `verticalAlign` is `"center"` or `"bottom"`, `scroll <= 1`, and `autoSize` is `"none"`, `EditText` computes the remaining inner height `avail_h = bounds.height() - 2 * GUTTER` and applies a vertical offset of `(avail_h - text_h) / 2` for `"center"` or `avail_h - text_h` for `"bottom"`, clamped to at least zero. Because `EditText` applies that offset inside its layout-to-local matrix, glyphs, the caret, selection highlights, mouse hit-testing, and link hit-testing all shift together without changing `scroll`, `maxscroll`, or `autoSize`.

### Window chrome shells

#### `window` (`bwaui_lib_containers.swf`)

`window` registers to `scaleform_as2.com.swtor.window.SWTORWindow` (extending `scaleform_as2.com.scaleform.Window` and `UIComponent`). Its child clips are `background`, `wallet`, `backgroundHeader` (`tabFrame`), and `content` (which holds `hit`, `panelBase`, `panelGroup`, `btnBar`, and `btnClose`). It is designed as a tabbed window and has **no `content.textField`**. Its `backgroundHeader` spans `y = 32..82` (`tabFrame` placed at `y = 26` with shape `y = 6..56`), and `content.panelGroup` starts at `y = 86`.

- Safe content placement starts at `y >= 88`.
- Because `window` has no `textField`, `mount_chrome` creates a 1:1 `SWTOREuro` `TextField` named `__ohTitle` directly on `menu_clip` at `(28, 38)` with size `(width - 84, 28)` and color `0xE8D8A0`.
- `SWTORWindow.configUI()` wires `content.btnClose` to `onClickBtnClose`, which dispatches `"closeWindow"`. `mount_chrome` listens for `"closeWindow"` on `chrome_clip` rather than overwriting `btnClose.onRelease`.
- Dragging binds `onPress`, `onRelease`, and `onReleaseOutside` on `content.hit` (or `hit`) to close any open `Dropdown` widgets in the menu, call `startDrag` clamped to stage bounds, and call `stopDrag` followed by a `Moved` event.

#### `window_small` (`bwaui_lib_containers.swf`)

`window_small` also registers to `SWTORWindow`. Its child clips are `background`, `contentbg`, `contentbgrounded`, and `content` (which holds `hit`, `panelGroup`, `textField`, and `btnClose`). Unlike `window`, it includes `content.textField` at `(22, 29)` with bounds `[-2, 471, -2, 29.2]`, and its `content.panelGroup` starts at `y = 59.1` (`contentbgrounded` at `y = 60`).

- Safe content placement starts at `y >= 64`.
- `mount_chrome` writes `title.toUpperCase()` directly to `content.textField.text` in addition to setting `chrome_clip.title`.
- Close and drag wiring match `window` (`"closeWindow"` on `chrome_clip` and drag handlers on `content.hit`).

#### `StandardWindowFrame` (`bwaui_standard_window.swf`)

`StandardWindowFrame` is a legacy v10 frame with 9-slice grid `[129.35, 145.25, 328.0, 340.4]` and children `mc_bg`, `mc_depthMC`, and `mc_dragArea`. It has no `DoInitAction` and no `textField`, so `mount_chrome` creates `__ohTitle` on `menu_clip` and binds drag handlers on `mc_dragArea`.

#### `DialogShell` (`bwaui_dialog.swf`)

`bwaui_dialog.swf` provides eight supported templates (`DefaultDialog`, `ErrorDialog`, `InputDialog`, `DualInputDialog`, `TextAreaDialog`, `CheckboxDialog`, `ListDialog`, and `ButtonListDialog`) driven by `as.UI.Window.Dialog.*`. Base children include `mc_background` (`common_dialog_window`), `mc_button0`, `mc_button1` (`ButtonWithText`), `mc_closeButton` (`smallButtonClose`), `mc_messageText`, and `mc_titleTextbox`. `mount_chrome` sets `titleText`, `dialogWidth`, `dialogHeight`, and `modal`, calls `Layout()`, and binds `mc_closeButton` via `bind_button_click_or_release`.

#### `ModalBlocker` (`bwaui_modalblocker_window.swf`)

`disabled` in `bwaui_modalblocker_window.swf` is a full-screen dimmer clip attached as `__ohModalBlocker` at `(-pos_x, -pos_y)` sized to `(stage_w, stage_h)` when `MenuSpec::modal` is `true`. It sets `useHandCursor = false` and a no-op `onPress` handler so clicks outside the modal window are swallowed.

### Interactive and display widgets

#### `Dropdown` (`bwaui_lib_lists.swf` -> `dropDownMenuWithLabel`)

`dropDownMenuWithLabel` registers to `SWTORDropdownMenu` with 9-slice grid `[42.5, 127.5, 7.5, 22.5]`, an embedded `textField` at `(12.25, 6.25)`, and `_updateLabel = true`. `DropdownMenu.prototype` defaults to `_dropdownWidth = -1`, `offsetX = 2`, `offsetY = -10`, and `extent = -4`, which shifts the popup 10 px upward into the button and narrows it when `dropDownList` attaches. In addition, `SWTORDropdownList.validateNow()` resizes its authored `bg` sprite from `_cacheW` and `container._height` before `container` has finished laying out, leaving a narrow ~140 px single-row strip behind row 0 while lower `dropDownItemRenderer` rows render with transparent backgrounds over underlying widgets.

`MenuBuilder` clamps button height to `24.0..=32.0`, sets `dropdownWidth = w`, `offsetX = 0`, `offsetY = 0`, `extent = 0`, `rowCount = items.len().clamp(1, 10)`, `dropdown = "dropDownList"`, and `itemRenderer = "dropDownItemRenderer"`, builds an array of `{ label, data }` objects for `dataProvider`, sets `selectedIndex`, writes the initial label to both `label` and `textField.text`, calls `invalidateData()`, and listens for `"change"` (emitting `selectedIndex`). `MenuBuilder` mounts all dropdowns in a second pass after non-dropdown siblings, wraps `open()` and `_dropdown.validateNow()`, hides the authored `bg` sprite, draws a full-size opaque dark slate backdrop (`0x0A131E` at 98% alpha with a 1 px `0x2F6690` border) directly on `_dropdown`, sizes `_dropdown` and its row renderers to the full button width `w`, positions `_dropdown` flush below the button at `(d._x, d._y + btn_h)`, raises `_dropdown` via `swapDepths(parent.getNextHighestDepth())`, and raises any ancestor `Container` clips up to `__ohContent` so nested dropdowns never draw behind later top-level siblings. Before hiding, unmounting, or starting a titlebar drag, the host closes any open dropdown (`isOpen == true`) via `close()`.

#### `Checkbox` (`bwaui_lib_buttons.swf` -> `checkbox_label`)

`checkbox_label` registers to CLIK `CheckBox` with native bounds around `89x29.25`, 9-slice grid `[50.0, 59.0, 26.25, 27.75]` (keeping the left checkbox square unstretched), and a `textField` at `(30.0, 3.25)`. Its authored `textField` defaults to `wordWrap = true` and `multiline = true`. `MenuBuilder` reads the clip's native `_height` after `attachMovie` and sizes it to `h.max(native_h)` so `_yscale` is never squashed below 100%, disables `wordWrap` and `multiline` on `textField`, widens `textField._width` to `(w - 30.0).max(60.0)`, sets `label`, `selected`, and `textField.text` (plus legacy `setLabel` and `setIsSelected`), and listens only to `"select"` (emitting `selected`) so each click produces a single `Change` event.

#### `ScrollingList` (`bwaui_lib_lists.swf` -> `ScrollingList` + `OldListItemRenderer`)

`ScrollingList` registers to `scaleform_as2.gfx.controls.ScrollingList`. Its default background shape is `130x122`, and `ScrollingList.draw()` resets `_xscale = _yscale = 100` after updating `__width` and `__height`, relying on each row renderer's `setSize()` to fill `availableWidth`. `MenuBuilder` maps empty or `"longListItem"` renderer requests to `"OldListItemRenderer"` (which registers to `scaleform_as2.gfx.controls.ListItemRenderer` and implements `textField`, `setListData`, `setData`, and `setSize`), sets `scrollBar = "scrollBarMed"`, sets `dataProvider` to `{ id, label, sublabel, icon, enabled, checked }` objects (satisfying `ListItemRenderer.hasData()` which checks `data.label != null`), and calls `invalidateData()`. Events bind `"itemClick"` (`RowSelect`) and `"itemDoubleClick"` (`RowDoubleClick`) using `"event_index"` payload extraction (`args[0].index`, falling back to `selectedIndex`).

#### `SearchBar` (`bwaui_library_components.swf` -> `search`)

`search` registers to `scaleform_as2.com.swtor.window.Search`. It wraps a child CLIK `TextInput` named `textInput`, exposes `label` delegating to `textInput.text`, and dispatches `"itemChanged"` when text changes and `"itemClick"` when submitted. `MenuBuilder` writes initial `query` and `"Search..."` `defaultText` onto `s.textInput` (without shadowing `s.text`), sets `s.label`, reads `textInput.text` in the `"text"` payload mode, and binds `"itemChanged"` and `"change"` to `Change` plus `"itemClick"` and `"enter"` to `Submit`.

#### `TextInput` (`bwaui_lib_textboxes.swf` -> `TextInput`)

`TextInput` registers to CLIK `TextInput` with 9-slice grid `[9.0, 19.0, 0.0, 28.0]` and an internal `textField`. Its `text` and `defaultText` setters call `updateText()` directly, and `TextInput.handleInput` dispatches `"keyDownEnter"` when the user presses Enter. `MenuBuilder` sets `text`, `defaultText`, and optional `maxChars`, binds `"change"` to `Change`, and binds both `"keyDownEnter"` and `"textInput"` to `Submit`.

#### `RadioGroup` (`RadioButton.swf` -> `RadioButton`)

`RadioButton` from `RadioButton.swf` is the CLIK `RadioButton` with 9-slice grid `[18.0, 100.15, 18.0, 19.0]` and an embedded `textField`. `MenuBuilder` creates a group container clip, attaches `<id>_<i>` clips stacked at `row_h = (h / len).max(20.0)`, assigns a menu-scoped `groupName` of `{menu_id}__{id}` so two menus with the same widget ID do not share one global CLIK `ButtonGroup`, sets `label`, `textField.text`, and `selected = (i == selected)`, and binds `"select"` with `__ohRadioIndex = i` to emit `Change` with the chosen index. When `MenuPatch::SetValue` targets a `RadioGroup`, it also updates each child `{id}_{i}.selected` property.

#### `TabBar` (`bwaui_tabs.swf` -> `Tabs`, fallback `ButtonBar.swf` -> `ButtonBar`)

`Tabs` drives `as.UI.Component.Tabs.ConversionTabs` (`addTab`, `selectTabByIndex`, `doLayout`, `setOnChangedSelectedCallback`), while `ButtonBar` is the CLIK `ButtonBar` (`dataProvider`, `selectedIndex`, `"change"` event). `MenuBuilder` prefers `Tabs` with fallback to `ButtonBar`, populates both APIs, passes `[idx]` as `args` in `addTab`, passes a `FunctionObject` (`listener.get("onEvent")`) to `setOnChangedSelectedCallback`, and reads `arg0` before `selectedIndex` when emitting `TabSelect`.

#### `Button` (`bwaui_lib_buttons.swf` and `bwaui_buttons.swf`)

`ButtonSkin` maps `NotchedPrimary` and `NotchedDefault` to `btn_notched` (`scale9=[39.05, 42.2, -1.75, 33.3]`, has `textField`), `NotchedGold` to `btn_notched_big_gold_DL` (`scale9=[84.95, 86.8, -8.4, 48.45]`, has `textField`), `Small` to `btn_small` (`scale9=[13.2, 26.2, 12.85, 25.95]`, icon-only with no `textField`), and `Standard`/`Accept`/`Decline`/`Delete`/`Green`/`Red` to `ButtonWithText*` in `bwaui_buttons.swf`. `MenuBuilder` sets `label`, calls `setText()`, and calls `bind_button_click_or_release`, which binds CLIK `addEventListener("click", ...)` when `addEventListener` exists and falls back to `onRelease` only on non-CLIK BioWare clips.

#### `Slider` (`bwaui_slider.swf` -> `Slider`)

`Slider` drives `as.UI.Component.SliderBar.SliderBar` with child clips `mc_knobButton`, `mc_leftButton`, `mc_rightButton`, `mc_valueTextbox`, and `mc_labelTextbox`. `MenuBuilder` calls `setWidth(w)`, `setRange(min, max, step)`, `setCurrentValue(value)`, sets `value`, passes a `FunctionObject` (`listener.get("onEvent")`) to `setOnValueChanged`, and binds CLIK `"change"`. When emitting `Change`, the handler reads `getCurrentValue()` or `args[0]` before falling back to `.value` because `SliderBar` tracks its live value in `m_currentValue`. `MenuBuilder` also wraps `mc_knobButton.onRelease` (`slider_knob_release_wrapper`) and `mc_knobButton.onReleaseOutside` (`slider_knob_release_outside_wrapper`) so releasing a slider drag emits `Release`.

#### `GridView` (`bwaui_gridview.swf` -> `GridView`)

`GridView` drives `as.UI.Component.GridView.GridView`. `MenuBuilder` passes the column array to `updateSettings`, passes the row matrix to `setData`, and registers `setCallBack` (`RowSelect`) and `setDoubleClickCallBack` (`RowDoubleClick`) with arguments `(handler_fn, listener)` in `(Function, context)` order using a `FunctionObject` (`listener.get("onEvent")`).

#### `ProgressBar` (`bwaui_bars.swf` and `bwaui_lib_bars.swf`)

`BarSkin` maps `Hueable` -> `hueable`, `Health` -> `health`, `Cast` -> `cast`, `Xp` -> `xp`, `Green` -> `greenLabeled`, and `Gold` -> `goldbar`. Timeline bar clips contain `mc_bar`, `mc_mask`, `mc_tail`, and `mc_hotspot`. `apply_progress_bar_state` clamps `fraction` to `0.0..=1.0`, sets `value`, sets `mc_bar._xscale = fraction * 100.0`, and applies `ColorTransform` RGB multiply tinting to `mc_bar` (or the root clip if `mc_bar` is absent).

#### `IconSlot` (`bwaui_slot.swf` -> `IconSlot` or `ConversionSlot`)

`IconSlot` has child clips `mc_icon` and `mc_stateGraphics`, while `ConversionSlot` exposes `setSlotIcon()` and `setQuantityText()`. `MenuBuilder` attaches `IconSlot` (falling back to `ConversionSlot`), calls `setSlotIcon(image_url)` and `mc_icon.loadMovie(image_url)` when `image_url` is non-empty, calls `setQuantityText` when `count > 1`, and sets `quality` when `quality > 0`. When `clickable` is `true`, `MenuBuilder` enables `useHandCursor` and binds `Click` via `bind_button_click_or_release`. When `label` is non-empty, it creates `__ohSlotLabel` at the bottom of the slot, draws a selection border via `update_selection_border` when `selected` is `true`, and applies `_alpha` when `alpha` is set.

#### `Divider` (`bwaui_lib_containers.swf` -> `hr*` and `gridDivider`)

`DividerStyle` maps `Solid` -> `hr`, `Dashed` -> `hrDashed`, `Fade` -> `hrFade`, `FadeBoth` -> `hrFadeBoth`, `Bracket` -> `hrBracket`, and `Double` -> `hrx2` (and `"Vertical"` on the wire maps to `gridDivider`). All are 9-sliced vector sprites with no child logic.

#### `Viewport`, `ColorSwatch`, `ColorGrid`, and `Container` wheel events

- `Viewport` creates a clip sized to `(w, h)`, loads `image_url` into a child bitmap via `load_viewport_bitmap`, and binds `onPress`, `onMouseMove`, `onRelease`, `onReleaseOutside`, and a mouse wheel listener to emit `Drag` (`{ dx, dy }`), `Release`, and `Wheel` (delta).
- `ColorSwatch` draws a solid RGB tile via `draw_color_swatch`, draws an outer highlight frame when `selected` is `true`, and emits `Click` when `clickable` is `true`.
- `ColorGrid` lays out `cols * rows` swatches via `draw_color_grid` from `colors` and emits `RowSelect` with the clicked cell index.
- `Container` registers `register_mouse_wheel_listener` when `wheel_events` is `true` so scrolling anywhere inside the container bounds emits `Wheel` with the delta.

## Host integration contracts

Custom menus integrate with six host systems in `crates/openhero/src/flash/` and `crates/flash_hud/src/`.

### Ordered Escape stack in `WindowRegistry`

`WindowRegistry` in `crates/openhero/src/flash/mod.rs` maintains `escape_stack: Vec<String>` with the oldest open window at index 0 and the topmost window at the end. Every frame, `reconcile_shipped_windows` synchronizes all 15 shipped game window booleans (`__shipped:game_options`, `__shipped:prefs`, `__shipped:char_sheet`, `__shipped:inventory`, `__shipped:abilities`, `__shipped:mission_log`, `__shipped:map`, `__shipped:ship`, `__shipped:crew_skills`, `__shipped:layout`, `__shipped:wardrobe`, `__shipped:taxi`, `__shipped:elevator`, `__shipped:vendor`, and `__shipped:pending_rewards`) onto the same stack alongside custom menus whose `close_on_escape` is `true`.

- Opening or focusing a custom menu calls `push_escape(id)`, moving it to the top of the stack.
- `WindowRegistry::set_focused` only sets `entry.focused = true` when `entry.open` is `true`, and `sync_and_drain` skips `set_focused` and `patch_custom_menu` whenever `!o.windows.is_open(&ev.menu_id)` so a queued event from a just-closed menu cannot leave `any_custom_open_or_focused()` trapped as `true`.
- Pressing Escape calls `pop_topmost_escape()`, closing only the topmost window (hiding a custom menu via `set_custom_menu_visible(id, false)` or invoking the shipped window's close event).
- Only when the Escape stack is empty does Escape clear the player's target, and only when nothing is targeted does it open `GameOptionsWindow`.

### Keyboard routing and `free_keys` gating

In `crates/openhero/src/flash/input.rs`, two gates coordinate keyboard input between gameplay hotkeys and Flash windows.

1. `free_keys` disables gameplay panel hotkeys (`C`, `B`, `L`, `M`, `P`, `F9`) whenever `overlay.typing()` is `true` or `overlay.windows.any_custom_open_or_focused()` is `true`.
2. `forward_keyboard` translates Bevy `KeyCode` events via `bevy_key_to_ruffle` into Ruffle `KeyDescriptor`s and forwards them to `HudThread::key` whenever `overlay.typing()`, `game.flash_prefs_open`, or `overlay.windows.any_custom_open_or_focused()` is `true` (and always forwards `Enter`, `NumpadEnter`, `Escape`, and `Tab`). Clipboard shortcuts (`Ctrl+V`, `Ctrl+C`, `Ctrl+X`, `Ctrl+A`) and text editing control keys (`Backspace`, `Delete`, `ArrowLeft`, `ArrowRight`, `Home`, `End`, and printable characters) are routed into `KeyInput::Control` and `KeyInput::Text`.
3. `HudThread` delays `blur_text()` until `KeyInput::Up(Enter | Escape)` so AVM1 `onKeyUp` listeners can still read `Selection.getFocus()`, and holds a 250 ms `text_release` guard after `Enter` or `Escape` down so the same keypress never leaks to gameplay keybinds.

### Dynamic `MenubarRegistry` entries

`MenubarRegistry` in `crates/flash_hud/src/menubar.rs` holds all built-in and custom categories and items behind a global `RwLock`. Subsystems register entries at startup via `flash_hud::menubar::register_custom_item(id, label, default_category)` (for example, `"openhero_mod_manager"` under `"options"`). Selecting a custom entry in `as.Menubar` calls `ExternalInterface.call("cmdOpenHeroMenubarSelect", id)`. In `crates/openhero/src/flash/commands.rs`, `drain_hud_commands` toggles built-in custom menus via `toggle_builtin_menu`, toggles any other window registered in `WindowRegistry`, or falls back to `call_external_callback("onMenubarSelect", [id])` for custom SWF controllers. For complex Bevy-rendered tools hosted inside `ModernWindow` shells (`openhero_wardrobe`, `openhero_save_game`, `openhero_load_game`, `openhero_travel`, and `openhero_spawner`), see [DOCKED-BEVY-PANELS.md](DOCKED-BEVY-PANELS.md).

The movie fills the dropdowns with its own items each time the menubar comes back after a conversation, the galaxy map or another screen that hides it. `apply_avm1_menubar` therefore marks the item lists it makes. `HudThread` looks for the mark every 100 ms and applies the player's menubar again when the movie has replaced the lists.

### Event-driven `GameOptionsWindow` buttons

Escape menu buttons are configured once via `HudThread::set_escape_menu_buttons(Vec<(String, String)>)` (for example `save`, `load`, and `openhero_mod_manager`). Instead of polling every tick, `FlashHud` sets `inject_game_options_pending = true` only when `onChangedGameOptionsEnabled(true)` is dispatched, and then calls `Player::inject_game_options_buttons` once. Inside `third_party/ruffle/core/src/external.rs`, `inject_game_options_buttons` hides Cancel, because the corner X and the Escape key close the window the same way. It attaches `as.UI.Component.ButtonWithText` instances copied from the hidden `mc_cancelBtn`. It then lays out every shown button from the top, with Exit to Main Menu and Quit Game last, and removes or hides obsolete `mc_oh_*Btn` clips if the button list changes later. Clicking `"save"` (`game_options_save_on_release`) or `"load"` (`game_options_load_on_release`) emits `cmdOpenHeroSaveMenu(mode)`, which opens the docked `openhero_save_game` or `openhero_load_game` `ModernWindow` shell; clicking any other injected button emits `cmdOpenHeroCustomEvent("game_options", id, "click", null)`.

### `OptionPageProvider` in `PreferencesWindow`

`OptionPageRegistry` in `crates/flash_hud/src/options.rs` lets any subsystem or mod append pages to SWTOR's `PreferencesWindow` by implementing `OptionPageProvider` (`id_prefix`, `pages`, `on_option_change`) and calling `register_option_page_provider(Arc::new(...))`. Each `CustomOptionDef` uses `OptionControlKind::Bool`, `Float`, or `Enum`. When the user changes a preference, `Bridge::answer_call` intercepts `cmdSetOptionValue` and `cmdOptionPreChangeCallback` and calls `route_option_command`, which matches the option ID prefix and dispatches to the owning provider.

### Audio dispatch via `cmdPlaySound`

When a `WidgetSpec::Button` specifies `sound: Some("play_gui_interface_buttonclick")`, `widget_event_handler` emits `ExternalInterface.call("cmdPlaySound", sound)` right before `cmdOpenHeroCustomEvent`. `Bridge` forwards `cmdPlaySound` to `commands.rs`, which calls `crate::ui_sound::request(sound)` whenever the HUD is visible so custom buttons play native Wwise UI audio.

### Drag coordinate persistence via `Moved(x, y)`

When a draggable window's titlebar is released, `titlebar_drag_release` calls `stopDrag()` and emits `cmdOpenHeroCustomEvent(menu_id, "chrome", "moved", { x, y })`. The host parses `{ x, y }` (or a 2-element list) into `saved_position: Option<[f32; 2]>`, updates the cached `MenuSpec` in `WindowRegistry` to use `MenuAnchor::top_left(x, y)`, and restores the window at the player's chosen position if it is remounted.

## Modding, scripting, hot reload, and AVM2 host

Mod authors can build custom menus without recompiling OpenHero using `.menu.txt` files, client-side scripting, live hot reload, or isolated AVM2 SWFs.

### `mod.txt` `ui_menus` declaration

In `crates/tor_vfs/src/package.rs`, `Manifest` accepts a `ui_menus` key in either bracketed array form (`ui_menus = ["ui/dps_meter.menu.txt", "ui/other.menu.txt"]`) or comma/space-separated form (`ui_menus ui/dps_meter.menu.txt`). Paths are relative to the mod package directory, deduplicated in declared order, and discovered automatically by `tor_vfs::package::scan`.

### `.menu.txt` grammar and `loc:` / `img://` helpers

`crates/flash_hud/src/menu_text.rs` parses plain-text menu files into `MenuSpec`. Comments start with `#` outside quotes. Key-value lines accept either `key = value` or `key value`.

Top-level keys are `id` (or `menu`), `title`, `chrome`, `dialog_kind`, `size` (`w h`), `width`, `height`, `anchor` (`centered [x y]`, `top_left [x y]`, or `<align> <x> <y> [anchor_type]`), `draggable`, `modal`, `close_on_escape`, and `cache_static_chrome`. Widget blocks use `<WidgetKind> <id> { ... }` (or `widget <WidgetKind> <id> { ... }`) and support all 18 `WidgetSpec` variants, including `Viewport`, `ColorSwatch`, `ColorGrid`, `IconSlot` (`clickable`, `selected`, `alpha`), and `Container` (`wheel_events` and nested widget blocks). `parse_menu_text` rejects non-finite (`NaN` or `inf`) floats in `parse_f32` and `parse_f64`, treats quoted `row` values containing `=` as bare labels instead of key-value pairs, and calls `spec.validate()` at the end of `parse_menu_text_with_loc`.

- `resolve_loc_tokens` resolves `loc:<id>[:<table>][:u|:l]` tokens (defaulting table to `"scaleform"` and applying optional `:u` uppercase or `:l` lowercase) against a mod's string lookup first, preserving unresolved tokens so Ruffle's `TEXT_TRANSLATOR` resolves them against base game `.stb` tables at render time.
- `normalize_img_url` normalizes backslashes to forward slashes, ensures an `img://` prefix, and rejects empty paths or `..` path-traversal segments.

### Scripting API and WIT envelopes

`crates/flash_hud/src/mod_script_api.rs` provides the scripting contract shared by Lua and WebAssembly mods.

- `ModUiHost` defines five operations: `register_menu`, `open_menu`, `close_menu`, `patch_menu`, and `on_menu_event`.
- `ModUiBridge` implements `ModUiHost`, enforces per-mod menu ownership (`PermissionDenied` if another mod touches a menu), validates specs on registration, checks `pending_commands.len() >= MAX_PENDING_COMMANDS` (`QueueFull`) before mutating `self.menus` in `register_menu`, caps pending outbound `UiHostCommand` items at `MAX_PENDING_COMMANDS` (1,024), caps `ModUiBridge::notices` at 1,024 entries (dropping the oldest on overflow), and dispatches inbound `CustomMenuEvent`s to registered callbacks.
- `ScriptBudget` and `BudgetTracker` bound every callback invocation to `DEFAULT_MAX_INSTRUCTIONS` (100,000 VM instructions) and `DEFAULT_MAX_MEMORY_BYTES` (4 MiB). Overruns produce non-fatal `ModScriptNotice::BudgetExceeded` records instead of crashing the host.
- `WitUiEnvelope<T>` wraps `WitUiCommand` and `WitUiEvent` JSON payloads with `wit_version = "openhero-mod-sdk/ui@0.1.0"` and `mod_id`.

### Hot reload with `OPENHERO_MOD_DEV=1`

`crates/openhero/src/flash/mod_hot_reload.rs` activates when `OPENHERO_MOD_DEV=1` (or `true`) is set in the environment. `ModHotReloadState` discovers `.menu.txt` files from `ui_menus`, `scripts/*.lua`, and `files/*.swf` or `files/*.gfx`, and polls their modification times at 2 Hz (every 500 ms).

- When a `.menu.txt` file changes, OpenHero unmounts the old menu (including its previous ID if renamed), re-parses the file, calls `spec.validate()`, updates `WindowRegistry` with the new specification and state, clears `previous_menu_id` if renamed, and remounts it in place if it was open.
- When a `.swf` or `.gfx` file changes, OpenHero unmounts any associated menu, calls `unregister_custom_movie` followed by `register_custom_movie` with the new bytes to invalidate the overlay cache, fetches `registry.custom_spec(id).cloned()`, and calls `thread.open_custom_menu(spec)` when the menu was open so the unmounted clip is recreated.
- When a `.lua` file changes, OpenHero unmounts menus owned by that script and appends the path to `pending_lua_reloads`.

### Isolated AVM2 host (`Avm2MenuHost`)

ActionScript 3 (AVM2) mod SWFs cannot execute inside `ui_hud.swf`'s AVM1 player. `crates/flash_hud/src/avm2_host.rs` provides `Avm2MenuHost`, which allocates a secondary Ruffle `Player` sized strictly to the menu's pixel dimensions `(width, height)` rather than the full screen. It shares `Arc<Descriptors>` via `SharedGpu` and `Arc<SwfFontCache>` via `GameData::swf_font_cache()`, renders directly into a host `DrawTarget` via `copy_into` or `blit_into` without ping-pong blitting, and pauses both `tick()` and `render_into_target()` whenever `visible` is `false`.

## What to avoid doing

Every pitfall below was hit during development, live testing in Ruffle against real `.tor` archives, or the post-implementation deep audit. Avoid all 26 anti-patterns when authoring menus or extending `MenuBuilder`.

1. **Do not attach `dropDownMenu` from `bwaui_lib_lists.swf`.** Symbol `dropDownMenu` (sprite 65) is an unskinned 20 by 20 pixel cyan placeholder with no `textField` and no 9-slice grid, so `setSize` stretches it into a blurry cyan rectangle with no label. Always attach `dropDownMenuWithLabel` (sprite 147) and explicitly set `dropdown = "dropDownList"` and `itemRenderer = "dropDownItemRenderer"`.
2. **Do not attach `checkbox` from `bwaui_lib_buttons.swf` or non-existent `Checkbox` without fallback.** Symbol `checkbox` (sprite 271) is a bare 20 by 20 pixel box with no `textField` and no 9-slice grid, so stretching it across a widget width blurs the box and hides the label. Always attach `checkbox_label` (sprite 189).
3. **Do not use `longListItem` as a `ScrollingList` `itemRenderer`.** Symbol `longListItem` (sprite 23 in `bwaui_lib_lists.swf`) is not registered to `ListItemRenderer`, has no `textField`, lacks `setListData` and `setSize`, and loops 138 frames of dark bars on the left third of the list. Always use `OldListItemRenderer` (sprite 113) or `dropDownItemRenderer` (sprite 142), and pass `{ label: "..." }` objects in `dataProvider` so `ListItemRenderer.hasData()` returns `true`.
4. **Do not reference `bwaui_lib_search.swf` or `SWTORSearchBar`.** Neither file nor symbol exists in the shipped game archives. Import `search` from `bwaui_library_components.swf` instead.
5. **Do not import `window` from `bwaui_panel_small_window_blank.swf` alongside `bwaui_lib_containers.swf`.** The blank panel's `window` symbol is a plain 1-frame bar that shadows `bwaui_lib_containers.swf`'s full `SWTORWindow` symbol in Ruffle's `Library`. Import `window` and `window_small` exclusively from `bwaui_lib_containers.swf`.
6. **Do not clamp `checkbox_label` height below its native ~29.25 px height or leave `wordWrap` enabled.** Clamping height to `22..=28` squashes `_yscale` below 100% and distorts the checkbox square, while the authored `wordWrap = true` wraps short labels inside narrow rects. Always use `h.max(native_h)`, set `textField.wordWrap = false` and `multiline = false`, and set `textField._width = (w - 30.0).max(60.0)`.
7. **Do not place child widgets inside the window header bar.** In `bwaui_lib_containers::window`, the dark recessed header bar spans `y = 32..82` and `content.panelGroup` starts at `y = 86`, so child controls must start at `y >= 88`. In `window_small`, the title `textField` and close button occupy `y = 29..58` and `contentbgrounded` starts at `y = 60`, so child controls must start at `y >= 64`.
8. **Do not mount `Dropdown` widgets before `ScrollingList` or `GridView` siblings without raising their popups.** Setting `d.dropdown = "dropDownList"` calls `PopUpManager.createPopUp`, which attaches `_dropdown` to `__ohContent` at `getNextHighestDepth()` during mount; any sibling mounted later receives a higher depth and draws over the open dropdown list. Always mount `Dropdown` widgets in a second pass after non-dropdown children and call `swapDepths(parent.getNextHighestDepth())` on `_dropdown` and `_dropdownRef` on mount, `"press"`, and `"click"`.
9. **Do not rely on `ScrollingList`'s `"change"` event for row clicks.** `CoreList.__set__selectedIndex` suppresses `"change"` whenever the player clicks an already-selected row, which breaks toggle lists and repeat actions. Bind `"itemClick"` and `"itemDoubleClick"` and read `args[0].index` (falling back to `selectedIndex`) so every click emits exactly one event.
10. **Do not assign `onRelease` directly on CLIK buttons.** Overwriting `onRelease` on a `scaleform_as2.gfx.controls.Button` (such as `btn_notched` or `xButtonClose`) shadows `Button.prototype.onRelease`, breaking CLIK state transitions and `"click"` dispatch. Check whether `addEventListener` exists and use `addEventListener("click", ...)` on CLIK clips; assign `onRelease` only on legacy non-CLIK BioWare clips (`ButtonWithText`, `smallButtonClose`).
11. **Do not bind `content.btnClose` directly on `SWTORWindow` chromes.** When `SWTORWindow.configUI()` runs on `onLoad`, it wires `content.btnClose` to `onClickBtnClose` and `Button.configUI()` overwrites `onRelease`, breaking listeners attached directly to `btnClose` during `attachMovie`. Instead, bind `"closeWindow"` on `chrome_clip` itself whenever `onClickBtnClose` and `addEventListener` are present.
12. **Do not call `mount_custom_menu` before pumping `executor.run()` for `openhero_widget_manifest.swf`.** `MovieClipLoader.loadClip` loads asynchronously through `NullExecutor`. Always loop `ensure_custom_menu_host`, `executor.run()`, and `player.tick(16 ms)` until `ensure_custom_menu_host` returns `true` (`__ohManifestLoaded == true`).
13. **Do not rely solely on CLIK property setters before `initialized == true`.** During `mount_custom_menu`, `onLoad` has not executed yet, so `Window.__set__title` and `SWTORDropdownMenu.invalidateData()` ignore updates while `initialized == false`. Always mirror initial text directly onto `textField.text` or `content.textField.text` alongside the CLIK property setter.
14. **Do not write `s.text` or listen only to `"change"` / `"enter"` on `bwaui_library_components::search`.** `scaleform_as2.com.swtor.window.Search` wraps a child clip named `textInput`, delegates `label` to `textInput.text`, and dispatches `"itemChanged"` and `"itemClick"`. Read and write `s.textInput.text` (never shadowing `s.text`) and bind `"itemChanged"` and `"itemClick"` alongside `"change"` and `"enter"` fallbacks.
15. **Do not map a toggleable item's active state to `ListRow.enabled`.** `scaleform_as2.gfx.controls.Button.prototype.setData(iData)` copies every property of the row object directly onto the `ListItemRenderer` `MovieClip` (`this[i] = iData[i]`). Setting `ListRow.enabled = false` sets `MovieClip.enabled = false` on that row renderer, which disables all mouse events (`onPress`, `onRelease`) in Flash and makes `[OFF]` rows unclickable so the player can disable an item but never re-enable it. Always keep `ListRow.enabled = true` for interactive rows and store the toggled state in `ListRow.checked` and the row label.
16. **Do not leave `DropdownMenu`'s default `offsetY = -10`, `_dropdownWidth = -1`, or `dropDownList.bg` unmanaged.** `DropdownMenu.prototype` defaults to `offsetY = -10` and `extent = -4`, which overlaps the bottom of the dropdown button, and `SWTORDropdownList.validateNow()` sizes its authored `bg` sprite before `container` finishes populating, leaving a ~140 px single-row black strip behind row 0 while lower rows render transparently over underlying widgets. Set `dropdownWidth = w`, `offsetX = 0`, `offsetY = 0`, `extent = 0`, and `rowCount`, wrap `open()` and `_dropdown.validateNow()`, hide `bg`, draw a full-size opaque dark slate backdrop on `_dropdown`, and place `_dropdown` flush at `(d._x, d._y + btn_h)`.
17. **Do not set `entry.focused = true` on a closed menu or apply queued `Patches` events after a menu closes.** `WindowRegistry::set_focused` must ignore focus requests when `entry.open` is `false`, and `sync_and_drain` must skip `set_focused` and `patch_custom_menu` when `!o.windows.is_open(&ev.menu_id)` so `any_custom_open_or_focused()` is never trapped as `true`.
18. **Do not hide or unmount a menu without clearing focus, closing dropdowns, stopping drag, and stashing `onEnterFrame`.** Hiding or unmounting must call `Selection.setFocus(null)` and `ExternalInterface.call("cmdSetFocus", false)` if focus is inside the menu, close any open `Dropdown` (`isOpen == true`) via `close()`, call `stopDrag()` on the menu clip, and stash `onEnterFrame` into `__ohSavedOnEnterFrame` on hide so `set_custom_menu_visible(true)` can restore it.
19. **Do not append `custom_menu_rects` without deduplicating against live `Player::visible_window_rects()`.** `Player::visible_window_rects()` already emits live bounds for every visible `__ohCustomWindow`, so `FlashHud::visible_window_rects()` must deduplicate by `name` and prefer the live `Player` rectangle to avoid stale pre-drag hit rectangles after dragging a menu.
20. **Do not pass string callback names or reversed arguments to `ConversionTabs`, `SliderBar`, or `GridView`, and do not read `.value` on `SliderBar`.** All three components invoke `FunctionObject` callbacks (`listener.get("onEvent")`), `GridView.setCallBack` and `setDoubleClickCallBack` take `(Function, context)` in reversed order, `ConversionTabs.addTab` must pass `[idx]` in `args`, and `SliderBar` must be read via `getCurrentValue()` or `args[0]` rather than `.value`.
21. **Do not bind only `"textInput"` on `TextInput` or bind both `"select"` and `"click"` on CLIK `CheckBox`.** SWTOR's `TextInput.handleInput` dispatches `"keyDownEnter"` on Enter, so bind `"keyDownEnter"` alongside `"textInput"`. A CLIK `CheckBox` dispatches both `"select"` and `"click"` per interaction, so bind `"select"` only.
22. **Do not use an unscoped `groupName` on `RadioGroup` or ignore child radio clips in `MenuPatch::SetValue`.** Scope `groupName` as `{menu_id}__{id}` so separate menus do not share one global CLIK `ButtonGroup`, and update `{id}_{i}.selected` when `SetValue` targets a `RadioGroup`.
23. **Do not mount a `Dropdown` inside a `Container` without raising ancestor `Container` clips.** `style_and_raise_dropdown_popup` must raise ancestor `Container` clips up to `__ohContent` via `swapDepths(parent.getNextHighestDepth())` so nested dropdown popups do not render behind later top-level siblings.
24. **Do not mount an empty shell when `ensure_custom_menu_host` fails, and do not call `set_custom_menu_visible` after `unmount_custom_menu` on `.swf` hot reload.** `open_custom_menu_now` must log an error and return early if the 16-tick manifest preload returns `false`, and `reload_custom_swf` must call `thread.open_custom_menu(spec)` when the menu was open.
25. **Do not remove `mc_cancelBtn` or leave obsolete `mc_oh_*Btn` clips attached.** The added buttons are copied from it, so hide Cancel through `m_cancelBtn.setVisible(false)` instead. Remove or hide obsolete `mc_oh_*Btn` clips when the button list changes.
26. **Do not skip `spec.validate()` in `parse_menu_text` or `reload_menu_text`, and do not mutate `ModUiBridge::menus` before checking `MAX_PENDING_COMMANDS`.** Reject non-finite floats and handle quoted `=` labels in `row` entries before calling `spec.validate()`, bound `ModUiBridge::notices` and `HudThread::custom_events_outbox` at 1,024 entries, and check `QueueFull` before overwriting `self.menus`.

## How to add a new custom menu and verify it

Follow this six-step recipe to add a new custom menu in Rust and verify both unit behavior and live `.tor` archive rendering.

### Step 1 Define the menu state and `MenuSpec`

Create a state struct (following `ModManagerState` in `crates/openhero/src/flash/custom_menus.rs`) with a `spec(&self) -> MenuSpec` method and a `handle_event(&mut self, ev: &CustomMenuEvent) -> MenuEventOutcome` method. Keep top-row widget coordinates at `y >= 88.0` for `WindowChrome::ModernWindow` or `y >= 64.0` for `WindowChrome::ModernSmallWindow`, use `"OldListItemRenderer"` for any `ScrollingList`, and set `Checkbox` height to at least `30.0`.

### Step 2 Register menubar and Escape menu triggers

Register a menubar item in `register_builtin_custom_menus()` using `flash_hud::menubar::register_custom_item(id, label, category_key)`. If the menu should also appear in the Escape menu, add `(id.to_string(), "LABEL".to_string())` to the vector passed to `o.thread.set_escape_menu_buttons(...)` in `custom_menus::sync_and_drain`.

### Step 3 Register the menu in `WindowRegistry`

Register the `MenuSpec` with `o.windows.register_custom_menu(spec, true)` so the menu participates in cursor freeing, `free_keys` gating, `forward_keyboard` routing, and the ordered Escape stack.

### Step 4 Route events and emit `MenuPatch` updates

In `custom_menus::sync_and_drain`, match `ev.menu_id` to your state's `handle_event(&ev)`. Return `MenuEventOutcome::Patches(vec![...])` to update widgets incrementally via `o.thread.patch_custom_menu`, `MenuEventOutcome::Close` to hide the window via `set_custom_menu_visible(id, false)`, and `MenuEventOutcome::Moved(pos)` to store `saved_position` and update the cached `MenuSpec` anchor.

### Step 5 Add unit and live verification tests

Add unit tests for your state transitions, filtering, Escape-stack ordering, and `Moved(x, y)` persistence in `crates/openhero/src/flash/custom_menus.rs`. When adding new widget symbols or `MANIFEST_IMPORTS` entries, extend `live_custom_menu_manifest_widgets_hit_test_keys_and_callbacks` in `crates/flash_hud/src/tests.rs` to assert that the symbol attaches cleanly, has expected geometry and child clips, and emits the expected `CustomMenuEvent` on synthetic mouse or key input.

### Step 6 Run the build and test commands

Run the incremental viewer build and all four verification test suites inside the `kjk-dev` container (respecting the 9-thread CPU cap).

```bash
# Incremental viewer build (never recompiles outside crates)
scripts/viewer-quick.sh

# Fast unit tests for flash_hud, openhero, and tor_vfs
cargo test --release -p flash_hud -j9
cargo test --release -p openhero -j9
cargo test --release -p tor_vfs -j9

# Live headless Ruffle verification against the installed .tor archives
cargo test --release -p flash_hud -j9 -- --ignored live_custom_menu --nocapture
```
