# Custom Flash menu injection framework

> **Status (29 December 2026): the framework is built, but no shipped menu uses it.**
>
> - **Built:** phases 1 and 2 of the [roadmap](#phased-implementation-roadmap), a way to add Preferences pages (`OptionPageProvider`, which only a test uses), `.menu.txt` files, and their hot reload under `OPENHERO_MOD_DEV=1`. The menu builder is in `third_party/ruffle/core/src/custom_menu.rs`.
> - **Changed since:** Preferences, the Escape menu, the Wardrobe and the addon list are Bevy windows, not `MenuSpec` menus. [`DOCKED-BEVY-PANELS.md`](DOCKED-BEVY-PANELS.md) describes them.
> - **Not built:** Lua and WASM bindings, and the menus of an addon's `ui_menus` in a normal run (they appear only after a file changes under `OPENHERO_MOD_DEV=1`). The host for ActionScript 3 movies exists, but only a test makes one. The crates `mod_lua`, `mod_wasm` and `viewer_mods` do not exist; they are proposals.
> - The worked example is an illustration, not code in the repository.

This document specifies the architecture for injecting custom menus into Star Wars The Old Republic interface movies inside OpenHero. Every custom menu uses native game window chrome, buttons, lists, fonts, and sound events so custom tools and mod interfaces match the shipped game interface. The framework is implemented on `main`; for the current 18-widget and 15-patch runtime contract, verified widget mechanics, and pitfall guide, see [FLASH-MENU-INJECTION-REFERENCE.md](FLASH-MENU-INJECTION-REFERENCE.md). For Bevy UI panels docked inside custom `ModernWindow` shells or shipped Scaleform windows, see [DOCKED-BEVY-PANELS.md](DOCKED-BEVY-PANELS.md). This design works alongside [FLASH-RUFFLE-RELIABILITY-AND-OPTIMIZATION-AUDIT.md](FLASH-RUFFLE-RELIABILITY-AND-OPTIMIZATION-AUDIT.md), which lists the runtime fixes and performance upgrades that this framework depends on.

## Architecture overview and injection mechanism

OpenHero runs the game interface inside Ruffle, an open-source Flash player written in Rust. The primary interface movie is `ui_hud.swf`, an ActionScript Virtual Machine 1 (AVM1, which runs ActionScript 2) movie that loads 42 child movies at runtime. Across all 448 interface movies shipped with the game, 444 movies use AVM1 and ActionScript 2. Only four space combat and bar movies (`bwaui_as3_bars.swf`, `bwaui_space_blip.swf`, `bwaui_space_overlay.swf`, and `bwaui_space_overlay_foreground.swf`) use ActionScript Virtual Machine 2 (AVM2, which runs ActionScript 3).

### Chosen injection mechanism

OpenHero adopts a hybrid architecture that hosts custom menus inside `ui_hud.swf`'s primary Ruffle `Player` instance. The framework combines three pieces that already fit Ruffle's execution model.

1. A lightweight manifest SWF (`openhero_widget_manifest.swf`) is served through the custom asset overlay on `GameData` and loaded into a dedicated container clip (`_root.openheroMenuHost`) inside `ui_hud.swf` via `MovieClipLoader.loadClip`. This manifest uses `ImportAssets2` (SWF tag 71) to preload the shared game widget libraries into Ruffle's symbol `Library` on demand.
2. A Rust-driven AVM1 procedural builder runs inside `mutate_with_update_context` to instantiate native game widgets with `attachMovie` (resolving symbols from the loaded libraries), configure Scaleform Common Lightweight Interface Kit (CLIK, Scaleform's ActionScript UI component library) properties, bind `ExternalInterface.call` event handlers, and register windows with `WindowManager` and `DepthManager`.
3. For standard modal prompts or tabbed panels, the builder optionally wraps a cloned game shell movie (`bwaui_panel_small_window_blank.swf`, `bwaui_panel_window.swf`, or `bwaui_dialog.swf`). For complex data-heavy tools where Bevy native UI is preferred, the framework continues to support docking a Bevy `Node` over a native game window's `content` rectangle or inside a custom `ModernWindow` shell as documented in [DOCKED-BEVY-PANELS.md](DOCKED-BEVY-PANELS.md).

```mermaid
flowchart TD
    RustApp["Rust feature or mod (MenuSpec)"] --> Registry["WindowRegistry and MenuManager"]
    Registry --> HudThread["HudThread command channel"]
    HudThread --> Builder["AVM1 MenuBuilder in Ruffle UpdateContext"]
    Manifest["openhero_widget_manifest.swf (ImportAssets2)"] --> RuffleLib["Ruffle shared Library"]
    TorLibs["Game bwaui_*.swf libraries"] --> RuffleLib
    Builder --> HostClip["_root.openheroMenuHost on ui_hud stage"]
    RuffleLib --> HostClip
    HostClip --> WM["WindowManager and DepthManager"]
    HostClip --> EI["ExternalInterface.call and addCallback"]
    EI --> Bridge["FlashHud Bridge and GameData"]
    Bridge --> RustApp
```

### Comparison against alternative mechanisms

We evaluated four candidate injection mechanisms before selecting the hybrid manifest plus procedural builder approach.

| Mechanism | Strengths | Weaknesses | Verdict |
| --- | --- | --- | --- |
| Build-time or runtime SWF synthesis with `ImportAssets2` | Works cleanly for static vector art and 9-slice frames without runtime tree construction. | `fmt_swtor::swf` lacks `ImportAssets2` and ActionScript 2 bytecode emitters. Authoring interactive CLIK lists, trees, and dropdowns requires a full ActionScript 2 compiler or bytecode assembler. | Used only for the tiny zero-logic `openhero_widget_manifest.swf` preloader. |
| Rust-driven AVM1 procedural instantiation inside `ui_hud.swf` | Requires no ActionScript compiler. Shares `_global`, `DepthManager`, `FocusHandler`, `PopUpManager`, fonts, and one `wgpu` render target. Delivers native 9-slice scaling, hover states, and sounds automatically. | Target library SWFs must be loaded into Ruffle's `Library` before `attachMovie` can instantiate their exported symbols. | Selected as the primary widget instantiation and layout engine. |
| Separate standalone Ruffle `Player` per custom menu | Isolates AVM2 (ActionScript 3) custom SWFs and protects against AVM1 prototype collisions. | Each `Player` duplicates `Descriptors`, font parsing, glyph atlases, and full-window 4x MSAA render targets (up to 132 MB of VRAM per 4K menu). Separate players also break z-order interleaving with `ui_hud` tooltips and modals. | Reserved only as an opt-in tight-rect fallback for AVM2 mod SWFs. |
| Cloning or repurposing existing shell SWFs (`bwaui_dialog`, `bwaui_panel_window`) | `bwaui_dialog.swf` provides 18 ready-made dialog layouts. `bwaui_panel_window.swf` wires close buttons and dragging automatically. | Fixed layouts cannot express arbitrary multi-pane custom tools without procedural child attachment inside `window.content`. | Selected as an optional chrome shell under the procedural builder. |

## Shared library asset resolution

Every game interface movie is stored in `.tor` archives as a Scaleform `.gfx` file (a compressed SWF variant with externalized `.dds` texture atlases referenced by Scaleform tag `1009`). OpenHero's `convert` module turns `.gfx` files into standard SWF bytes with embedded `DefineBitsLossless2` bitmaps and caches them on disk.

### Asset resolution pipeline

When `openhero_widget_manifest.swf` or a custom menu requests a library movie or symbol, resolution follows four deterministic steps.

1. `LOCAL_FILES` (moved onto per-`Player` `NavigatorBackend` state per `FA-14`) checks the custom asset overlay map on `GameData` first (`FA-15`), then checks loose mod overrides in `tor_vfs::Install`, and finally reads `/resources/gfx/gfx_production/<stem>.gfx` from the game archives.
2. When a movie contains `ImportAssets2` (tag 71, which appears 1,722 times across 316 game SWFs), Ruffle's `movie_clip::import_assets` synchronously preloads local `file://` imported SWFs during frame preload so every exported symbol is registered before `onLoadInit` executes.
3. When the procedural builder calls `attachMovie` to spawn a widget, Ruffle resolves the export name through the requesting movie's explicit `ImportAssets2` chain first (`FA-17`), then through `_root`'s library, and finally through `Library::instantiate_by_export_name_any`. Each library movie keeps its own `SwfMovie` entry in `Library` rather than deduplicating by URL across unrelated movies, which preserves multi-frame icon clips in `bwaui_lib_icons.swf`.
4. Text fields using `loc:<id>:<table>` keys translate automatically through the per-`Player` `TEXT_TRANSLATOR` hook, and dynamic icons load through the `img://<path>[:<width>,<height>]` protocol backed by `IMAGE_PROVIDER`.

### Font library resolution

Across all 448 game SWFs, 152 files embed `DefineFont2` or `DefineFont3` stubs that contain zero glyph outlines and rely on the shared font archive `/resources/gfx/fonts/swtor_fonts.gfx` (registered as `gfxfontlib.swf`). OpenHero parses the 16 vector font definitions in `swtor_fonts.gfx` once into a shared `Arc<SwfFontCache>` (`AS-02`) and registers them as Ruffle device fonts. Missing device fonts fall back to `SWTOREuro`.

| Font family | Embedded occurrences across 448 SWFs | Primary usage |
| --- | ---: | --- |
| `SWTOREuro` | 158 | Standard interface labels, titles, buttons, and body text |
| `Arial` | 24 | Legacy Scaleform CLIK template components |
| `SWEuro` | 13 | Authoring library labels inside `bwaui_library_components.swf` |
| `Aurek-Besh` | 5 | In-universe decorative headings and terminal screens |
| `Trajan Pro 3 Semibold` | 3 | Cinematic headers and title treatments |
| `Franklin Gothic Medium Cond` | 1 | Condensed numeric readouts |
| `Aurek-Besh_v` | 1 | Vertical Aurek-Besh decorative strips |
| `Times New Roman` | 1 | Fallback text field mapped to `SWTOREuro` at runtime |

## Complete SWTOR widget catalog

This catalog lists every reusable Flash UI design element discovered across the 448 game SWFs. All listed SWFs are AVM1 (ActionScript 2) and target SWF versions 8 through 11. A 9-slice grid (`DefineScalingGrid`, tag 78) lets a window frame or button stretch to arbitrary width and height without distorting its corners or borders.

### Window frames, chrome, and titlebar controls

| SWF filename | SWF version and stage | Exported symbol names and character IDs | Notes |
| --- | --- | --- | --- |
| `bwaui_standard_window.swf` | v10, 550x400 | `StandardWindowFrame` (24), `StandardWindowMedium` (18), `StandardWindowNoDongle` (8), `StandardWindowNoDongleSmall` (14), `common_dialog_window` (32), `StandardDialogNoFrameBG` (35), `StandardTitleFrame` (41), `StandardContentFrame` (59), `RedContentFrame` (50), `AlertContentFrame` (56), `StandardScrollFrame` (44), `StandardBox01` (77), `StandardBox02` (74), `StandardSlot` (71), `StandardSlotSelected` (68), `dongleBG` (62), `stroke` (38), `inset` (53), `spotlight` (47), `pillow` (80), `wallet` (65) | Imported by 113+ SWFs. Contains 20 9-slice grids and embeds `SWTOREuro`. |
| `bwaui_lib_containers.swf` | v11, 550x400 | `window` (192), `window_small` (35), `window_small2` (59), `window_sub` (125), `window_asymetrical` (47), `window_asymetrical_right` (109), `windowDialog` (173), `windowDialog_new` (18), `StandardWindowSmall` (89), `StandardContentFrame` (7), `nav_window` (145), `pnl_group` (13), `ViewStack` (2), `subWindowHeader` (135), `subWindowHeaderFrameTabs` (50), `subWindowHeaderFrameSquared` (128), `subWindowContainer` (53), `headerBG` (98), `headerBGColors` (70), `gridHeaderBar` (92), `contentbgrounded` (31), `windowContentBG2` (56), `contentbacker_bg_` (151), `cntFrame` (166), `frameTabAndInner` (112), `tabFrame` (188), `frame_codex` (148), `embossFrame` (76), `containerCushion` (79), `bg28x28_9Sliced` (82), `emptySlotGraphic` (73) | Imported by 43 SWFs. Contains 41 9-slice grids. Imports `xButtonClose`, `btn_small`, and `btn_bar` from `bwaui_lib_buttons.swf` and `walletWithBG` from `bwaui_lib_wallet.swf`. |
| `bwaui_library_components.swf` | v11, 1200x1200 | `window` (635), `window_small` (164), `StandardWindowSmall` (34), `StandardWindowFrameNoDongleSmallBG` (29), `StandardWindowFrameDepthNoDongleSmallMC` (31), `StandardWindowFrameDragArea` (33), `StandardContentFrame` (792), `window_inset` (26), `window_widget` (152), `window_widget_toggle` (120), `window_banner` (661), `contentFrame` (43), `contentFrameRounded` (40), `content_backer` (45), `headerBar` (23), `WindowTitle` (804), `pnl_group` (213), `collapse` (616), `icon_collapseTabArrow` (615), `btnPanelExpand` (617) | Imported by 43 SWFs. Contains 85 9-slice grids and embeds `SWEuro`. |
| `bwaui_panel_window.swf` | v11, 1570x870 | `panelwindow` (3) | Generic large panel host shell. Imports `window` from `bwaui_lib_containers.swf`. |
| `bwaui_panel_small_window.swf` | v11, 1570x870 | `panelsmallwindow` (3) | Generic small panel host shell. Imports `window_small` from `bwaui_lib_containers.swf`. |
| `bwaui_panel_small_window_dialog.swf` | v11, 1570x870 | `panelsmallwindow` (3) | Dialog-styled small panel shell. Imports `windowDialog_new` from `bwaui_lib_containers.swf`. |
| `bwaui_panel_small_window_blank.swf` | v11, 550x400 | `xButtonClose` (11), `window` (16) | Blank panel window shell. Imports `pnl_group`. |
| `bwaui_buttons.swf` (window controls) | v10, 550x400 | `smallButtonClose` (463), `smallButtonCloseRed` (459), `smallButtonCloseSmallX` (451), `smallButtonCloseTiny` (447), `smallButtonPlusMinus` (198), `smallButtonPlusMinusAlt` (192), `smallButtonPlusMinusSeperate` (186), `smallButtonDragger` (386) | Titlebar close, collapse, and resize-handle controls. |
| `bwaui_lib_buttons.swf` (window controls) | v11, 550x400 | `xButtonClose` (269), `collapse` (35), `btn_panelExpand` (40) | Modern v11 window close and panel expand controls. |

### Tabs and tab bars

| SWF filename | SWF version and stage | Exported symbol names and character IDs | Notes |
| --- | --- | --- | --- |
| `bwaui_tabs.swf` | v11, 550x400 | `Tabs` (67), `DefaultTab` (62), `TopTabs` (2), `TopTab` (18), `FullTopTabs` (54), `LogWindowTab` (47), `rotated_tab_pane` (50), `PackExplorerStashTab` (37), `PackExplorerPackTab` (40) | Imported by 17 SWFs. Contains 12 9-slice grids. |
| `bwaui_lib_buttons.swf` (tabs) | v11, 550x400 | `btn_bar` (112), `btn_bar_tab` (110), `btn_bar_tab1` (170), `btn_bar_tab2` (105), `btn_bar_tab_sub` (231), `btn_bar_tab_sub_new` (237), `btn_breadCrumb_Left` (151), `btn_breadCrumb_Right` (160), `btn_breadCrumb_Left_icon` (137), `btn_breadCrumb_Right_icon` (130) | Modern v11 tab bars and breadcrumb controls. |
| `bwaui_library_components.swf` (tabs) | v11, 1200x1200 | `btnTab` (341), `btnTab_sub` (337), `btn_bar` (796), `btn_bar_tab` (678), `btn_bar_tab1` (676), `btn_bar_tab2` (609), `btn_bar_tab_sub` (777), `btn_bar_tab_sub_light` (550), `btn_breadCrumb_1` (526), `btn_breadCrumb_2` (524) | Alternate component library tab skins. |
| `ButtonBar.swf` | v8, 550x400 | `ButtonBar` (1) | Base Scaleform CLIK button bar. |
| `CLIK_Components.swf` | v8, 550x400 | `ButtonBar` (29) | Bundled CLIK button bar component. |

### Standard, primary, notched, and icon buttons

| SWF filename | SWF version and stage | Exported symbol names and character IDs | Notes |
| --- | --- | --- | --- |
| `bwaui_buttons.swf` (labeled buttons) | v10, 550x400 | `ButtonWithText` (892), `NewButtonWithText` (598), `NewRedButtonWithText` (583), `ButtonWithTextAccept` (886), `ButtonWithTextDecline` (862), `ButtonWithTextDeclineLeft` (858), `ButtonWithTextBack` (873), `ButtonWithTextDelete` (849), `NewButtonWithTextDelete` (597), `ButtonWithTextGreen` (804), `ButtonWithTextRed` (670), `ButtonWithTextOrange` (758), `ButtonWithTextPurple` (681), `ButtonWithTextEmpty` (845), `ButtonWithTextArrow` (882), `ButtonWithTextFancyFrame` (844), `ButtonWithTextFancyFrameBlue` (834), `ButtonWithTextFancyFrameBoldBlue` (826), `ButtonWithTextFancyFrameGreen` (815), `ButtonWithTextPage` (715), `ButtonWithTextPageWithInnerFrame` (704) | Imported by 130 SWFs across 271 tag occurrences. Contains 65 9-slice grids and 153 total exports. |
| `bwaui_buttons.swf` (icon buttons) | v10, 550x400 | `smallButtonAccept` (541), `smallButtonDecline` (411), `smallButtonDelete` (407), `smallButtonOptions` (228), `smallButtonHelp` (328), `smallButtonInfo` (291), `smallButtonQuestion` (159), `smallButtonReset` (149), `smallButtonSave` (126), `smallButtonLoad` (257), `smallButtonLock` (254), `smallButtonLeft` (276), `smallButtonRight` (143), `smallButtonUp` (25), `smallButtonDown` (389), `smallButtonLeftArrow` (273), `smallButtonRightArrow` (140), `smallButtonDownArrow` (388), `smallButtonLargeLeft` (282), `smallButtonLargeRight` (279), `smallButtonRotateLeft` (131), `smallButtonRotateRight` (129), `smallButtonZoom` (16), `smallButtonEmpty` (372), `buttonSmallIcon` (900), `buttonLargeIcon` (910), `btn_small` (1001) | Compact icon and directional buttons. |
| `bwaui_lib_buttons.swf` | v11, 550x400 | `btn_notched` (274), `btn_notched_DL` (265), `btn_notched_big` (164), `btn_notched_big_DL` (90), `btn_notched_big_gold_DL` (86), `btn_notched_credit` (56), `btn_small` (175), `btn_small_DL` (32), `btn_small_noBG` (25), `btn_SmallBox` (31), `btn_SmallBoxNo9` (171), `btn_imgAndText` (222), `btn_imgAndTextDL` (174), `btn_upsell` (14), `btn_upsellDL` (13), `btn_upsellText` (12), `accButton` (219), `accButtonHeader` (204), `btn_accordion_base` (115) | Imported by 54 SWFs. Contains 32 9-slice grids and 36 exports. |
| `bwaui_library_components.swf` (buttons) | v11, 1200x1200 | `btn` (621), `btn_Main` (781), `btn_MainDL` (690), `btn_Blue` (543), `btn_BlueDL` (542), `btn_BlueGreen` (539), `btn_Green` (488), `btn_Gold` (493), `btn_Purple` (460), `btn_RedOrange` (451), `btn_White` (374), `btn_notched` (587), `btn_notched_green` (475), `btn_image` (784), `btn_image_nobg` (788), `btn_ImageText` (641), `btn_small` (629), `btn_small_gold` (444), `btn_spin` (768) | Colored action buttons and image-text buttons. |
| `bwaui_mtx_buttons.swf` | v10, 550x400 | `UpsellButton` | Imported by 13 SWFs for Cartel and promotional actions. |
| `bwaui_button_list.swf` | v10, 550x400 | `ButtonList` (7) | Vertical or horizontal button group container. |

### Checkboxes, radio buttons, sliders, and steppers

| SWF filename | SWF version and stage | Exported symbol names and character IDs | Notes |
| --- | --- | --- | --- |
| `bwaui_selectable_component.swf` | v10, 550x400 | `Checkbox` (35), `CheckboxWithoutLabel` (34), `XCheckbox` (16), `RadioButton` (28) | Imported by 25 SWFs. Primary checkbox and radio set. |
| `bwaui_lib_buttons.swf` (selectable) | v11, 550x400 | `checkbox` (271), `checkbox_label` (189), `checkbox_icon` (270) | Modern v11 checkboxes. |
| `bwaui_library_components.swf` (selectable) | v11, 1200x1200 | `checkbox` (559), `checkbox_label` (647), `checkbox_small` (750), `checkbox_eye` (756), `btn_radio` (454) | Includes visibility-eye toggle checkbox. |
| `CheckBox.swf` and `RadioButton.swf` | v8, 550x400 | `CheckBox` (15), `RadioButton` (15) | Base Scaleform CLIK components. |
| `bwaui_slider.swf` | v10, 550x400 | `Slider` (24), `SliderCharacterCreate` (29) | Imported by 4 SWFs. Contains 2 9-slice grids. |
| `bwaui_lib_textboxes.swf` (stepper) | v11, 550x400 | `NumericStepperHr` (8) | Horizontal numeric stepper with increment arrows. |
| `Slider.swf`, `NumericStepper.swf`, `OptionStepper.swf` | v8, 550x400 | `Slider` (11), `slider_track` (10), `slider_thumb` (7), `NumericStepper` (22), `OptionStepper` (26) | Base Scaleform CLIK sliders and steppers. |

### Dropdowns, combo boxes, and pulldowns

| SWF filename | SWF version and stage | Exported symbol names and character IDs | Notes |
| --- | --- | --- | --- |
| `bwaui_pulldown.swf` | v10, 550x400 | `Pulldown` (15), `PulldownWithLabel` (14), `GridviewPulldown` (18), `BlackPulldown` (48), `DisciplinePulldown` (60), `ContactPulldown` (44), `ContactInfo` (34) | Imported by 19 SWFs. Contains 7 9-slice grids. |
| `bwaui_pull_down.swf` | v10, 550x400 | `PullDown` (17), `PullDownCharacterSheet` (12) | Imported by 10 SWFs. Contains 3 9-slice grids. |
| `bwaui_pulldown_window.swf` | v10, 550x400 | `Scrollbar` (11), `defaultOption` (55), `descOption` (54), `checkboxOption` (59), `contactOption` (57), `disciplineOption` (52), `activityRoleOption` (34) | Popup option list renderers for `Pulldown`. |
| `bwaui_pulldown_window_with_title.swf` | v10, 550x400 | `Scrollbar` (11), `mainMenuOption` (138), `mainMenuOptionMTX` (129), `activityRoleOption` (148) | Titled dropdown renderers used by the top menubar. |
| `bwaui_lib_lists.swf` (dropdowns) | v11, 550x400 | `dropDownMenu` (65), `dropDownMenuWithLabel` (147), `dropDownMenuWithLabelIcon` (97), `dropDownMenuWithLabelIconLarge` (58), `dropDownList` (138), `dropDownItemRenderer` (142), `dropDownWithIconItemRenderer` (89) | Modern v11 `SWTORDropdownMenu` and `SWTORDropdownList` skins. |
| `bwaui_library_components.swf` (dropdowns) | v11, 1200x1200 | `DropDownMenu` (312), `DropDownMenuWithLabel` (308), `DropDownList` (317), `DropDownItemRenderer` (322) | Alternate v11 dropdown component skins. |
| `DropdownMenu.swf` | v8, 550x400 | `DropdownMenu` (58) | Base Scaleform CLIK dropdown menu. |

### Scrollbars, lists, tables, grids, trees, slots, and pagination

| SWF filename | SWF version and stage | Exported symbol names and character IDs | Notes |
| --- | --- | --- | --- |
| `bwaui_scrollbar.swf` | v10, 550x400 | `Scrollbar` (11) | Imported by 52 SWFs. Contains 2 9-slice grids. |
| `bwaui_lib_lists.swf` (scrollbars and lists) | v11, 550x400 | `scrollBarMed` (98, thumb 77, track 71), `scrollBarSmallBlue` (13, thumb 9, track 12), `scrollBarTerminal` (123, thumb 119, track 122), `scrollBarForMask` (78), `scrollMask` (80), `OldScrollBar` (134, thumb 130, track 133), `ScrollingList` (66), `ScrollingMultiRendererList` (2), `swtorList` (82), `TileList` (87), `DataGridHeader` (151), `longListItem` (23), `cibItemRenderer` (68), `OldListItemRenderer` (113), `old_li_bg_odd` (101), `old_li_bg_even` (104), `old_li_selected` (108) | Imported by 37 SWFs. Contains 31 9-slice grids. Primary list and scrollbar library for v11 panels. |
| `bwaui_library_components.swf` (scrollbars) | v11, 1200x1200 | `scrollbar` (746), `scrollbar_track_tintable` (744), `scrollbar_thumb_tintable` (745), `OldScrollBar` (554), `ScrollBar_thumb` (15), `ScrollBar_track` (553), `ScrollBar_upArrow` (8), `ScrollBar_downArrow` (18) | Includes tintable scrollbar track and thumb. |
| `ScrollBar.swf` | v8, 550x400 | `ScrollBar` (24), `ScrollIndicator` (10) | Base Scaleform CLIK scrollbar. |
| `bwaui_gridview.swf` | v10, 550x400 | `GridView` (7), `GridViewRow` (50), `GridViewTitleRow` (49), `GridViewCell` (125), `GridViewTitleCell` (84), `GridViewTitleCellSelectable` (83), `GridViewButtonCell` (127), `GridViewCheckboxCell` (122), `GridViewIconCell` (117), `GridViewIconButtonCell` (119), `GridViewBarCell` (133), `PullDownGridView` (76), `PullDownTitleCell` (72), `PullDownViewCell` (68) | Imported by 11 SWFs. Contains 12 9-slice grids. Full multi-column sortable table system. |
| `bwaui_treeview.swf` | v11, 550x400 | `TreeView` (16), `TreeViewTitleNode` (11), `TreeViewNode` (15), `CleanTreeViewNode` (178), `CleanTitleTreeViewNode` (179), `PreferencesTreeViewNode` (44), `IconTreeViewNode` (135), `CurrencyTreeViewNode` (171), `CurrencyTreeViewTitleNode` (170), `ContextMenu`, `ContextMenuLeaf`, `contextBG` | Imported by 18 SWFs (and `ui_hud.swf` directly). Contains 29 9-slice grids. |
| `bwaui_slot.swf` and `bwaui_slot_container.swf` | v10, 550x400 | `ConversionSlot` (236), `ConversionSlotAltBG` (221), `ConversionSlotQuickslot` (220), `ConversionIconButton` (174), `iconButtonWithText` (177), `IconSlot` (92), `IconSlotGoldFrame` (91), `QualityRing` (235), `QualityRingPips` (232), `SlotContainer` (1), `Divider` (5) | `bwaui_slot.swf` is imported by 66 SWFs and contains 5 9-slice grids. |
| `bwaui_pagination_component.swf` | v11, 550x400 | `SimplePagination` (7), `SimplePaginationLargeButton` (4) | Imported by 5 SWFs for paged catalogs. |

### Text inputs, search boxes, labels, and tooltips

| SWF filename | SWF version and stage | Exported symbol names and character IDs | Notes |
| --- | --- | --- | --- |
| `bwaui_textbox.swf`, `bwaui_textBox.swf`, `ui_textbox.swf` | v8, 1024x1024 | `ConversionTextbox` (3) | Imported 276 times across the corpus for single-line and multi-line text fields. |
| `bwaui_lib_textboxes.swf` | v11, 550x400 | `TextInput` (12), `CreditInput` (10), `NumericStepperHr` (8) | Modern v11 text and currency input fields. |
| `bwaui_library_components.swf` (text) | v11, 1200x1200 | `TextInput` (773), `TextInputSquare` (191), `TextInputGreen` (196), `ta_textArea` (199), `search` (208), `lbl_header` (802), `lbl_body` (799), `lblHeader3_18` (245), `lblHeader3_16` (248), `lblBody1_14` (257), `lblBody1_12` (260), `lblBody2_16` (250), `lblBody2_14` (252), `lblBody2_12` (254), `lblMoney_14` (243) | Styled text inputs, multi-line text areas, search box, and typography presets. |
| `bwaui_lib_search.swf` | v11, 550x400 | `TextInput`, `SWTORSearchBar`, `search` | Search bar with clear button and filter icon. |
| `Label.swf`, `TextInput.swf`, `TextArea.swf` | v8, 550x400 | `Label` (4), `TextInput` (7), `TextArea` (7) | Base Scaleform CLIK text components. |
| `bwaui_tooltip.swf` | v8, 1024x1024 | `tooltipObject` (5) | Imported by `ui_hud.swf` and 4 other movies. |
| `bwaui_tooltip_window.swf` | v8, 1024x1024 | `tooltipBaseRenderer` (227), `tooltipHeaderRenderer` (200), `tooltipBodyRenderer` (218), `tooltipTitleAndBodyRenderer` (4), `tooltipTextFieldRenderer` (9), `tooltipHRRenderer` (82), `tooltipLeftAndRightRenderer` (78), `tooltipRightRenderer` (72), `tooltipGearRenderer` (225), `tooltipHyperlinkRenderer` (221), plus 12 specialized tooltip renderers | Modular stacked tooltip layout system. |

### Progress bars, dividers, modal dialogs, and faction skins

| SWF filename | SWF version and stage | Exported symbol names and character IDs | Notes |
| --- | --- | --- | --- |
| `bwaui_bars.swf` | v10, 550x400 | `hueable` (260), `health` (95), `cast` (155), `loadBar` (92), `xp` (76), `restXp` (80), `greenLabeled` (248), `blueLabeled` (253), `purpleLabeled` (240), `redLabeledLarge` (232), `greenLabeledLarge` (244), `blueLabeledLarge` (252), `purpleLabeledLarge` (236), `thickGreenBar` (12), `pvpGreen`, `pvpGold`, `pvpPurple`, `pvpRed`, `pvpStamina`, `influenceBar` (204), `prestigeBar` (218), `energyStyles` (154, containing `style1` through `style9`) | Imported by 24 to 35 SWFs. Contains 23 9-slice grids. `hueable` accepts `ColorTransform` tinting. |
| `bwaui_lib_bars.swf` | v11, 550x400 | `barBg` (21), `solidMetaFull` (10), `solidMetaBg` (17), `solidGreenFull` (18), `thickGreenBarBg` (3), `objectiveBarFill` (24), `smGreenBar` (25), `goldbar` (26) | Modern v11 progress bars. |
| `bwaui_lib_containers.swf` (dividers) | v11, 550x400 | `hr` (185), `hrx2` (142), `hrDashed` (138), `hrFade` (176), `hrFadeBoth` (182), `hrBracket` (179), `gridDivider` (95) | Horizontal and grid section dividers. |
| `bwaui_lib_icons.swf` (divider) | v11, 550x400 | `divider` (60) | Vertical or compact icon divider. |
| `bwaui_dialog.swf` | v8, 1024x1024 | `DefaultDialog` (86), `ErrorDialog` (83), `InputDialog` (67), `DualInputDialog` (85), `TextAreaDialog` (40), `CheckboxDialog` (87), `ListDialog` (60), `ButtonListDialog` (88), `BarDialog` (89), `IconDialog` (80), `ImageDialog` (69), `ServerQueueDialog` (45), `RefundAlertDialog` (55), `ItemBindingDialog` (66), `MTXOptionDialog` (59), `EmailValidationDialog` (84), `GuildHeraldryDialog` (82), `VentureLoginDialog` (36), `imgFaction` (22) | Contains 7 9-slice grids. Imports from `bwaui_standard_window`, `bwaui_buttons`, `bwaui_lib_containers`, `bwaui_lib_buttons`, `bwaui_selectable_component`, `bwaui_bars`, and `bwaui_scrollbar`. |
| `bwaui_modalblocker_window.swf` and `bwaui_blackout_window.swf` | v8, 1024x1024 | `disabled` (3), `BlackOutMC` (3) | Full-screen modal input blockers and dimmers. |
| `bwaui_buttons.swf` (faction and alignment) | v10, 550x400 | `buttonFactionGraphics` (921), `buttonFactionIcon` (922), `smallButtonPublicListingRepublic` (165), `smallButtonPublicListingEmpire` (174), `smallButtonChosenAlignmentLight` (479), `smallButtonChosenAlignmentDark` (491), `largeButtonChosenAlignmentLight` (564), `largeButtonChosenAlignmentDark` (572) | Faction and Light/Dark alignment visual indicators. |
| `bwaui_character_create.swf` and `bwaui_legacy_class.swf` | v10-v11 | `imgFaction` (25), `impClassContainer`, `repClassContainer` | Faction emblem and class-tree containers. |
| `spc_overlay_tut_imp_m01/03/05.swf` and `spc_overlay_tut_rep_m01/03/05.swf` | v11 | Space tutorial overlay clips | Faction-specific space tutorial graphics. |

## Declarative Rust menu builder API and data binding model

Custom menus are declared in Rust using a serializable `MenuSpec` tree in a new `crates/flash_hud/src/custom_menu.rs` module. The `HudThread` sends `MenuSpec` definitions to the Ruffle worker thread, where `MenuBuilder` instantiates native game symbols and maintains a widget-ID to `MovieClip` lookup table.

### Declarative specification types

Every menu declares an identifier, a chrome shell, layout anchor rules, optional faction theme accent, and a tree of typed `WidgetSpec` nodes.

```rust
pub struct MenuSpec {
    pub id: String,
    pub title: String,
    pub chrome: WindowChrome,
    pub size: [f32; 2],
    pub anchor: MenuAnchor,
    pub draggable: bool,
    pub modal: bool,
    pub close_on_escape: bool,
    pub cache_static_chrome: bool,
    pub children: Vec<WidgetSpec>,
}

pub enum WindowChrome {
    StandardFrame,            // bwaui_standard_window::StandardWindowFrame
    ModernWindow,             // bwaui_lib_containers::window
    ModernSmallWindow,        // bwaui_lib_containers::window_small
    DialogShell(DialogKind),  // bwaui_dialog templates (DefaultDialog, InputDialog, CheckboxDialog, ListDialog, ButtonListDialog)
    BlankPanel,               // bwaui_panel_small_window_blank::window
    Borderless,               // Empty container with hit-catcher shape
}

pub enum WidgetSpec {
    Label { id: String, rect: Rect, text: String, style: LabelStyle },
    Button { id: String, rect: Rect, label: String, skin: ButtonSkin, sound: Option<String> },
    Checkbox { id: String, rect: Rect, label: String, checked: bool },
    RadioGroup { id: String, rect: Rect, options: Vec<String>, selected: usize },
    Slider { id: String, rect: Rect, min: f64, max: f64, step: f64, value: f64 },
    Dropdown { id: String, rect: Rect, items: Vec<String>, selected: usize },
    TextInput { id: String, rect: Rect, text: String, placeholder: String, max_chars: u32 },
    SearchBar { id: String, rect: Rect, query: String },
    TabBar { id: String, rect: Rect, tabs: Vec<String>, active: usize },
    ScrollingList { id: String, rect: Rect, rows: Vec<ListRow>, item_renderer: String },
    GridView { id: String, rect: Rect, columns: Vec<GridColumn>, rows: Vec<Vec<String>> },
    ProgressBar { id: String, rect: Rect, skin: BarSkin, fraction: f32, tint_rgb: Option<u32> },
    IconSlot { id: String, rect: Rect, image_url: String, quality: u8, count: u32 },
    Divider { id: String, rect: Rect, style: DividerStyle },
    Container { id: String, rect: Rect, visible: bool, children: Vec<WidgetSpec> },
}
```

### Event-driven data binding model

Custom menus never poll `ExternalInterface` inside `onEnterFrame`. Instead, the host and ActionScript communicate through two symmetric, event-driven channels.

1. Host-to-Flash state diffs use `MenuPatch` records. When Rust state changes (such as a slider value, filtered list rows, or tab visibility), the host sends a `Vec<MenuPatch>` (`SetText`, `SetChecked`, `SetValue`, `SetRows`, `SetVisible`, `SetEnabled`, `SetImage`, and `SetProgress`) over `HudThread`. Inside `UpdateContext`, `MenuBuilder` looks up the target `MovieClip` by `(menu_id, widget_id)` in an `O(1)` map and updates only the dirty properties, calling `invalidateData()` or `invalidate()` on CLIK widgets so they redraw on the next frame.
2. Flash-to-Host UI events use `CustomMenuEvent` records. When the builder attaches a widget, it binds a lightweight AVM1 listener (such as `addEventListener("click", ...)` or `onChanged`) that calls `ExternalInterface.call("cmdOpenHeroCustomEvent", menu_id, widget_id, event_kind, payload)`. `Bridge` routes `"cmdOpenHeroCustomEvent"` to a dedicated `CustomMenuEvent` queue (capped per `FA-12`) without hitting `gets_item` or `gets_ability` (`BR-01`).
3. Direct callback invocation uses `ExternalInterface.addCallback`. For custom mod SWFs that supply their own ActionScript controller, `FlashHud::call_external_callback` (`FA-05`) invokes registered callbacks directly using `into_avm1_direct` (`FA-02`) so empty strings never turn into `"null"`.

## Runtime contracts

Every custom menu obeys six runtime contracts so it behaves identically to shipped game windows and does not degrade frame times.

### Lifecycle and visibility-gated ticking

Custom menus move through five explicit states managed by `WindowRegistry` (`FA-30`).

1. In the Registered state, the menu's `MenuSpec` and optional menubar item are registered in `WindowRegistry` before or after `Stage::Ready`. Calls made before `Stage::Ready` queue in `FlashHud::queued` (`FA-10`).
2. In the Preloaded state, the first time any custom menu opens, `MenuManager` loads `openhero_widget_manifest.swf` into `_root.openheroMenuHost` if it is not already loaded. This pulls in the required `bwaui_*` libraries once per session.
3. In the Mounted and Visible state, `MenuBuilder` creates `_root.openheroMenuHost.<menu_id>`, attaches the chrome and widgets, tags the root clip with `__ohCustomWindow = true`, registers its bounding rectangle in the lock-free hit-test table (`IN-02`), and registers the window with `DepthManager`.
4. In the Hidden and Paused state, closing a menu sets `_visible = false`, removes its bounding rectangle from the hit-test table, clears any active `onEnterFrame` handlers on its clips, and stops pushing `MenuPatch` updates until it reopens. Hidden menus consume zero `tick()` and zero `render()` time.
5. In the Unmounted and Disposed state, destroying a menu calls `dispose()` on any `img://rtt_*` `BitmapData` instances it created (`FA-18`), calls `removeMovieClip()`, and removes its entries from `WindowRegistry` and `DepthManager`.

### Focus, keyboard routing, and Escape stack

Keyboard input flows through the upgraded `forward_keyboard` system (`FA-35`), which maps every Bevy `KeyCode` (including `ArrowUp`, `ArrowDown`, `PageUp`, `PageDown`, `Space`, `Tab`, `Enter`, `Escape`, function keys, and modifier keys) to Ruffle `KeyDescriptor`s whenever a custom menu or editable `TextInput` holds focus.

- `FocusHandler` and `InputDelegate` manage tab order and arrow-key list navigation inside the custom menu.
- `HudThread` defers `blur_text()` until `KeyInput::Up(Enter | Escape)` (`FA-26`) so `onKeyUp` handlers in custom text inputs can read `Selection.getFocus()`.
- `WindowRegistry` maintains an ordered Escape stack of open windows (both shipped game windows and custom menus with `close_on_escape: true`). Pressing Escape closes the topmost open window first and only opens the Escape menu when the stack is empty.

### Mouse input, hit-testing, and drag safety

- `HudThread` coalesces consecutive `Mouse::Move` events per batch (`IN-01`) so rapid cursor motion runs one hit-test per tick.
- `WindowRegistry` publishes a lock-free Z-ordered list of visible custom menu and game window bounding rectangles (`IN-02`), eliminating the 2 ms synchronous `hits_stage()` main-thread stall on world clicks.
- Every custom menu chrome root attaches an invisible hit-catcher clip (`useHandCursor = false`, empty `onPress` handler) matching its background bounds so `mouse_hits_stage()` (`FA-44`) always returns `true` over window backgrounds and never leaks clicks to the 3D camera.
- Draggable custom windows bind their titlebar `hit` clip to `startDrag` / `stopDrag` (clamped to stage bounds) and emit a `Moved(x, y)` event so the host can persist window coordinates.

### Z-order and depth management

Because custom menus live inside `ui_hud.swf`'s primary Ruffle `Player`, they share `as.UI.DepthManager` with every shipped game window. Clicking a custom menu brings it in front of other windows via `DepthManager`, while game tooltips (`bwaui_tooltip.swf`), context menus (`bwaui_treeview.swf`), and modal blockers (`bwaui_modalblocker_window.swf`) always render above normal windows. This completely avoids the `GlobalZIndex(-1)` versus `GlobalZIndex(20)` occlusion bug (`FA-36`) that affects docked Bevy panels.

### Scaling, anchors, and HiDPI coordinates

- All custom menus render on `ui_hud.swf`'s `StageScaleMode::NoScale` stage aligned to `TOP | LEFT`.
- `MenuAnchor` uses the same 9-position compass alignment codes as `GUIProfileManager` (`1` top-left through `9` center) plus pixel offsets `(x, y)` and `WindowManagerAnchorTypes::ANCHOR_TYPE_EDGE` (`2`) so windows remain draggable.
- Every coordinate passed across `pointer()`, `prefs_dock_state()`, `NameplateMovie::sync`, and `MenuBuilder` uses explicit typed coordinate wrappers distinguishing logical stage pixels from physical HUD pixels (`FA-31`).
- Custom windows tagged with `__ohCustomWindow = true` are skipped by `reveal_loaded_panel_windows` anchor overrides (`FA-32`) and by `fix_stretched_edit_texts` (`FA-43`).
- Static chrome containers set `cacheAsBitmap = true` (`RP-02`) so Ruffle composites cached bitmaps instead of re-tessellating window borders every frame.

### Faction and alignment theming

The game does not ship separate Republic and Empire window frame SWFs. Every standard window uses the unified dark blue-slate metallic chrome from `bwaui_lib_containers.swf` and `bwaui_standard_window.swf`, tinted by the active color table returned from `ExternalInterface.call("getsGUIColorTable")`.

Custom menus apply faction and alignment theming in three ways.

1. `MenuBuilder` reads semantic colors (headers, highlights, borders, warning text, and quality tiers) from `GameData::colour_table()` (`FA-21`) so custom text matches game panels.
2. Menus that represent character, guild, or campaign data can attach `buttonFactionIcon` (`bwaui_buttons.swf` id 922), `imgFaction` (`bwaui_dialog.swf` id 22), or `smallButtonPublicListingRepublic` and `smallButtonPublicListingEmpire` (`bwaui_buttons.swf` ids 165 and 174), and switch frame labels (`"republic"` or `"empire"`) based on the active character's faction.
3. Custom progress bars and dividers attach `hueable` (`bwaui_bars.swf` id 260) and apply a `ColorTransform` tint matching Republic blue (`0x3A8CE8`), Empire crimson (`0xC83232`), Light Side cyan (`0x66CCFF`), or Dark Side red (`0xD42828`), alongside `smallButtonChosenAlignmentLight` and `smallButtonChosenAlignmentDark` (`bwaui_buttons.swf` ids 479 and 491).

## Hosting custom menus in existing screens and standalone windows

The framework supports both extending shipped game screens and opening standalone custom windows.

### Extending existing game screens

1. Extending the top menubar (`as.Menubar`) replaces the fixed `MenubarCategory` array and `const ALL_MENU_ITEMS` slice (`FA-30`) with a dynamic `MenubarRegistry`. Any Rust subsystem or mod calls `register_menubar_item(MenubarItemDef)` to add a dropdown entry to an existing category or to a dynamically allocated custom category (`FA-33`). Selecting the entry fires `cmdOpenHeroMenubarSelect` with the item ID and toggles the registered window in `WindowRegistry`.
2. Extending `PreferencesWindow` replaces the hardcoded `option_description_data` builder (`FA-40`) with an `OptionPageProvider` registry. Features and mods append named pages and typed option records (checkboxes, sliders, and dropdowns) under the `"OpenHero"` or `"Mods"` tree node, and receive `cmdSetOptionValue` callbacks routed by option ID prefix.
3. The Escape menu is a docked Bevy window since December 2026, so a new button is an entry in its `MENU` list (`crates/openhero/src/flash/game_windows/mod.rs`). Buttons are no longer injected into `GameOptionsWindow`.
4. Extending existing tabbed panels (`CharacterSheet`, `LogWindow`, and `Inventory`) lets a custom tab attach native widgets inside a new `SWTORPanelGroup` panel clip or dock a Bevy `Node` over the panel's `content` bounds when Bevy-specific widgets (such as a 3D viewport picker) are required.

### Standalone custom windows using game chrome

1. Standard procedural windows use `MenuManager::open(spec)` to mount a new clip inside `_root.openheroMenuHost`, attach `bwaui_lib_containers::window` (or `bwaui_standard_window::StandardWindowFrame`), set the title text and close button (`xButtonClose` or `smallButtonClose`), enable titlebar dragging, and lay out all child `WidgetSpec`s.
2. Modal confirmation and input dialogs use `MenuManager::open_dialog(DialogSpec)` to attach the matching template from `bwaui_dialog.swf` (`DefaultDialog`, `InputDialog`, `CheckboxDialog`, `ListDialog`, or `ButtonListDialog`) over `bwaui_modalblocker_window::disabled` so modal focus and dimming match native game dialogs.
3. Isolated AVM2 (ActionScript 3) custom SWFs open a tight-rect secondary `Player` sized to the menu's actual pixel bounds rather than the full screen, share `Arc<Descriptors>` (`RP-07`) and `Arc<SwfFontCache>` (`AS-02`), render directly into a `DrawTarget` without ping-pong blitting, and pause ticking when hidden.

## Modding and scripting extensibility

The custom menu framework integrates directly with [MODDING-SUPPORT-DESIGN.md](MODDING-SUPPORT-DESIGN.md) so mod authors can add menus without recompiling OpenHero.

- An addon package declares `ui_menus = ["ui/dps_meter.menu.txt"]` in `addon.txt`. OpenHero parses the plain-text definition into a `MenuSpec`, resolves `loc:` keys through the mod's additive `strings/<lang>.txt` table, and resolves `img://` textures through `tor_vfs` overrides and the `GameData` custom asset overlay (`FA-15`).
- Client-side Lua scripts in `crates/mod_lua` (cosmetic and safe when co-op peers differ) call `ui.register_menu(spec)`, `ui.open_menu(id)`, `ui.patch_menu(id, patches)`, and `ui.on_menu_event(id, callback)`. Every Lua callback runs under the per-callback instruction and memory budget defined in `MODDING-SUPPORT-DESIGN.md`.
- Rust mods compiled to WebAssembly in `crates/mod_wasm` access the same `MenuSpec`, `MenuPatch`, and `CustomMenuEvent` API through the versioned `openhero-mod-sdk` WIT interface.
- When `OPENHERO_MOD_DEV=1` is set and a `.menu.txt`, `.lua`, or custom `.swf` file changes on disk, OpenHero unmounts the affected menu, invalidates its entry in the custom asset overlay, and remounts it in place without restarting the viewer.

## End-to-end worked example

This worked example builds a standalone **Mod Manager** window (`openhero_mod_manager`) using native `bwaui_lib_containers`, `bwaui_lib_buttons`, `bwaui_lib_search`, `bwaui_lib_lists`, `bwaui_selectable_component`, and `bwaui_pulldown` widgets.

### Step 1 Declare the menu specification in Rust

```rust
pub fn mod_manager_spec(profiles: Vec<String>, rows: Vec<ListRow>) -> MenuSpec {
    MenuSpec {
        id: "openhero_mod_manager".into(),
        title: "MOD MANAGER".into(),
        chrome: WindowChrome::ModernWindow,
        size: [680.0, 520.0],
        anchor: MenuAnchor::centered(0.0, 0.0),
        draggable: true,
        modal: false,
        close_on_escape: true,
        cache_static_chrome: true,
        children: vec![
            WidgetSpec::Dropdown {
                id: "profile_select".into(),
                rect: Rect::new(24.0, 52.0, 240.0, 28.0),
                items: profiles,
                selected: 0,
            },
            WidgetSpec::SearchBar {
                id: "mod_search".into(),
                rect: Rect::new(280.0, 52.0, 220.0, 28.0),
                query: String::new(),
            },
            WidgetSpec::Checkbox {
                id: "only_sim_mods".into(),
                rect: Rect::new(516.0, 56.0, 140.0, 22.0),
                label: "Sim mods only".into(),
                checked: false,
            },
            WidgetSpec::Divider {
                id: "top_rule".into(),
                rect: Rect::new(20.0, 88.0, 640.0, 4.0),
                style: DividerStyle::FadeBoth,
            },
            WidgetSpec::ScrollingList {
                id: "mod_list".into(),
                rect: Rect::new(24.0, 100.0, 632.0, 344.0),
                rows,
                item_renderer: "longListItem".into(),
            },
            WidgetSpec::Button {
                id: "btn_apply".into(),
                rect: Rect::new(416.0, 462.0, 112.0, 32.0),
                label: "APPLY".into(),
                skin: ButtonSkin::NotchedPrimary,
                sound: Some("play_gui_interface_buttonclick".into()),
            },
            WidgetSpec::Button {
                id: "btn_close".into(),
                rect: Rect::new(540.0, 462.0, 112.0, 32.0),
                label: "CLOSE".into(),
                skin: ButtonSkin::NotchedDefault,
                sound: Some("play_gui_interface_buttonclick".into()),
            },
        ],
    }
}
```

### Step 2 Register the menubar entry and open trigger

At startup, `viewer_mods` registers `MenubarItemDef::custom("openhero_mod_manager", "Mod Manager", MenubarCategory::Options)` with `MenubarRegistry` and registers `openhero_mod_manager` in `WindowRegistry`. When the player selects **Mod Manager** from the Options dropdown, `Bridge` forwards `cmdOpenHeroMenubarSelect("openhero_mod_manager")`, and `viewer_mods` sends `HudThread::open_custom_menu(mod_manager_spec(...))`.

### Step 3 Widget attachment inside Ruffle

Inside `UpdateContext`, `MenuBuilder` verifies that `openhero_widget_manifest.swf` is loaded on `_root.openheroMenuHost`, then executes the attachment sequence.

1. Creates `_root.openheroMenuHost.openhero_mod_manager`, sets `__ohCustomWindow = true`, and attaches an invisible background hit-catcher (`useHandCursor = false`, empty `onPress`).
2. Attaches `window` from `bwaui_lib_containers.swf` scaled to `680x520` (preserving its 9-slice corners), sets its title text field to `"MOD MANAGER"`, enables `cacheAsBitmap = true` on the static frame clip, wires `xButtonClose` to emit `("openhero_mod_manager", "chrome_close", "click", null)`, and wires the titlebar `hit` clip for dragging.
3. Attaches each child symbol (`dropDownMenu` from `bwaui_lib_lists.swf`, `SWTORSearchBar` from `bwaui_lib_search.swf`, `Checkbox` from `bwaui_selectable_component.swf`, `hrFadeBoth` from `bwaui_lib_containers.swf`, `ScrollingList` with `scrollBarMed` and `longListItem` from `bwaui_lib_lists.swf`, and two `btn_notched` clips from `bwaui_lib_buttons.swf`), sets their CLIK properties, and registers click/change listeners that call `ExternalInterface.call("cmdOpenHeroCustomEvent", ...)`.
4. Registers the clip with `DepthManager` and publishes its `[x0, y0, x1, y1]` bounds to the lock-free hit-test table.

### Step 4 Live interaction and state updates

When the player types `"wardrobe"` into `mod_search`, the `SWTORSearchBar` listener fires `cmdOpenHeroCustomEvent("openhero_mod_manager", "mod_search", "change", "wardrobe")`. Rust filters the mod list and sends a single `MenuPatch::SetRows { widget_id: "mod_list", rows: filtered }` to `HudThread`. `MenuBuilder` updates `mod_list.dataProvider` and calls `mod_list.invalidateData()`. When the player clicks `btn_apply`, the button plays `play_gui_interface_buttonclick` via `cmdPlaySound`, Rust activates the selected profile, and clicking `btn_close` or pressing Escape hides the window and pauses its ticking.

## Testing and verification strategy

Every stage of the menu injection pipeline requires automated tests and live game-archive traces before handoff.

1. Rust unit tests in `crates/flash_hud` verify `MenuSpec` validation, `WindowRegistry` Escape stack ordering, `MenubarRegistry` dynamic registration, `MenuPatch` serialization, and `Value` marshaling (verifying `MovieClip` path conversion per `FA-01` and empty-string preservation per `FA-02`).
2. Headless Ruffle integration tests run bounded Ruffle `Player` instances against the real game `.tor` install to verify that `openhero_widget_manifest.swf` preloads every cataloged `bwaui_*` library without parse errors, that `attachMovie` instantiates every widget type in the catalog, that `mouse_hits_stage()` returns `true` over window backgrounds (`FA-44`), that keyboard navigation (`ArrowUp`, `ArrowDown`, `Tab`, `Enter`, and `Escape`) reaches focused widgets (`FA-35`), and that `ExternalInterface.addCallback` invokes ActionScript handlers cleanly (`FA-05`).
3. Live archive end-to-end traces run the compiled `openhero` viewer pipeline against the live install to verify spawn positions, 9-slice scaling at 1080p and 4K HiDPI (`scale_factor` 1.0 and 2.0), `DepthManager` click-to-front ordering against `CharacterSheet` and `Inventory`, tooltip z-order above custom windows, `cmdPlaySound` Wwise dispatch on button clicks, and zero CPU or GPU growth when custom menus are hidden.

## Phased implementation roadmap

Implementation proceeds in four phases, explicitly sequenced after the prerequisite fixes cataloged in [FLASH-RUFFLE-RELIABILITY-AND-OPTIMIZATION-AUDIT.md](FLASH-RUFFLE-RELIABILITY-AND-OPTIMIZATION-AUDIT.md).

### Phase 1 Foundation prerequisites

Phase 1 lands the blocking reliability and performance fixes before building `MenuBuilder`. These fixes cover per-`Player` asset hooks and the custom SWF overlay (`FA-14`, `FA-15`, and `FA-41`), `Value` marshaling and `ExternalInterface.addCallback` (`FA-01`, `FA-02`, and `FA-05`), dynamic `WindowRegistry` and `MenubarRegistry` (`FA-30` and `FA-33`), full keyboard forwarding and hit-test fixes (`FA-35`, `FA-44`, `IN-01`, and `IN-02`), and safe fixup scoping (`FA-32`, `FA-43`, `AV-01`, `AV-02`, and `BR-01`).

### Phase 2 Manifest preloader and procedural MenuBuilder

Implement `openhero_widget_manifest.swf` generation (with `ImportAssets2` for the core `bwaui_*` libraries), `crates/flash_hud/src/custom_menu.rs` (`MenuSpec`, `WidgetSpec`, `MenuPatch`, `CustomMenuEvent`), and the AVM1 `MenuBuilder` inside `third_party/ruffle/core/src/external.rs`. Validate all core widget types (frames, buttons, labels, checkboxes, sliders, dropdowns, text inputs, scrolling lists, dividers, progress bars) in headless Ruffle tests.

### Phase 3 Existing screen extensions and first production menus

Add dynamic `OptionPageProvider` support to `PreferencesWindow` (`FA-40`), migrate the Escape menu save/load injection to event-driven hooks (`AV-01`), and build the first production custom menus (such as the Mod Manager and Wardrobe Quick-Preview) using `MenuSpec` to prove native chrome, sound events, HiDPI scaling, and `DepthManager` z-ordering.

### Phase 4 Modding API, Lua and WASM bindings, and optional AVM2 host

Expose `MenuSpec`, `MenuPatch`, and `CustomMenuEvent` to `ui/*.menu.txt` mod files, `crates/mod_lua`, and `crates/mod_wasm`, with `OPENHERO_MOD_DEV=1` hot reload. Add the optional tight-rect secondary `Player` host (sharing `Arc<Descriptors>` and `Arc<SwfFontCache>` per `RP-07` and `AS-02`) for compiled ActionScript 3 mod SWFs.
