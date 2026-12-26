# Flash and Ruffle reliability and optimization audit

This document catalogs every failure point, architectural hazard, and performance optimization identified in OpenHero's Flash and Ruffle integration. The audit covers `crates/flash_hud/`, `crates/viewer_hud/`, `crates/openhero/src/flash/`, `crates/openhero/src/hud_bridge.rs`, and `third_party/ruffle/`. Every finding was verified against the current source files and cross-checked against [UI-LATENCY-AUDIT.md](file:///run/media/system/HD2/working%20files/OpenHero/docs/UI-LATENCY-AUDIT.md), [OPTIMIZATION-AUDIT.md](file:///run/media/system/HD2/working%20files/OpenHero/docs/OPTIMIZATION-AUDIT.md), and [OPTIMIZATION-AND-ISSUE-PLAN.md](file:///run/media/system/HD2/working%20files/OpenHero/docs/OPTIMIZATION-AND-ISSUE-PLAN.md). This catalog serves as the engineering remediation companion to [FLASH-MENU-INJECTION-FRAMEWORK.md](file:///run/media/system/HD2/working%20files/OpenHero/docs/FLASH-MENU-INJECTION-FRAMEWORK.md).

## Audit summary and prior audit cross-check

The reliability audit identifies 44 verified failure points (`FA-01` through `FA-45`, excluding `FA-04` which was verified as a false positive because `d.object1_or_undef()` always produces `Avm1Value::Object(_)`), and the performance audit identifies 27 concrete optimizations (`RP-01` through `RP-08`, `AV-01` through `AV-06`, `BR-01` through `BR-05`, `AS-01` through `AS-05`, and `IN-01` through `IN-03`).

### Failure findings by severity

| Severity | Count | Finding identifiers |
| --- | ---: | --- |
| Critical | 9 | `FA-01`, `FA-02`, `FA-14`, `FA-15`, `FA-23`, `FA-24`, `FA-25`, `FA-30`, `FA-41` |
| High | 19 | `FA-03`, `FA-05`, `FA-06`, `FA-07`, `FA-08`, `FA-16`, `FA-17`, `FA-18`, `FA-19`, `FA-26`, `FA-27`, `FA-32`, `FA-33`, `FA-34`, `FA-35`, `FA-36`, `FA-42`, `FA-43`, `FA-44` |
| Medium | 13 | `FA-09`, `FA-10`, `FA-11`, `FA-12`, `FA-20`, `FA-21`, `FA-22`, `FA-28`, `FA-29`, `FA-37`, `FA-38`, `FA-39`, `FA-45` |
| Low | 3 | `FA-13`, `FA-31`, `FA-40` |
| Total | 44 | `FA-01` through `FA-45` (excluding false positive `FA-04`) |

### Performance optimizations by impact

| Impact | Count | Optimization identifiers |
| --- | ---: | --- |
| High | 12 | `RP-01`, `RP-02`, `RP-03`, `RP-04`, `AV-01`, `AV-02`, `BR-01`, `BR-02`, `AS-01`, `AS-02`, `IN-01`, `IN-02` |
| Medium | 13 | `RP-05`, `RP-06`, `RP-07`, `RP-08`, `AV-03`, `AV-04`, `AV-05`, `BR-03`, `BR-04`, `AS-03`, `AS-04`, `AS-05`, `IN-03` |
| Low | 2 | `AV-06`, `BR-05` |
| Total | 27 | `RP-01` through `IN-03` |

### Status of prior UI latency audit items

Several items from `docs/UI-LATENCY-AUDIT.md` have landed in the current codebase, while five items remain open or have regressed.

- Landed items are `UI-01` (frame request and `Prepare` promotion), `UI-02` (discrete input forces draw), `UI-03` (`pending_panel_events` flush), `UI-04` (`hits_stage()` on press), `UI-07` (`next_tick_gap` 30 Hz clamp), `UI-08` (sleep in all stages), `UI-10` (skip `build_hud` when covered), `UI-11` (`Feed::copy_from` in-place reuse), `UI-12` (`BAR_CACHE` and `Arc<str>`), `UI-13` (`set_plate` quantization), `UI-16` (`DrawTarget` direct `copy_texture_to_texture` with `PremultipliedHudMaterial`), `UI-17` (`RENDER_WORLD` images), `UI-19` (`warm_panel` during `Settling`), `UI-22` (`PANEL_FIXUP_PATIENCE`), and `UI-23` (background `spawn_image_prefetch`).
- Open or regressed items are `UI-05` (`prefs_dock_state()` still runs on every `pointer_moved` tick, tracked in `AV-03`), `UI-06` (`fix_stretched_edit_texts` still runs in both `advance()` and `render_*()` and allocates a `Vec` per container, tracked in `AV-02`), `UI-14` (`render_minimap` still re-renders all 65,536 pixels on CPU when only facing changes, tracked in `RP-08`), `UI-15` (`FlashSet` still chains 15 systems sequentially in `Update`, tracked in `AV-05`), and `StageQuality::High` (4x MSAA was re-enabled as the default in `hud_quality()`, tracked in `RP-01`).

### Prerequisites for the custom menu injection framework

The table below identifies the subset of findings that must be resolved before or during Phase 1 of [FLASH-MENU-INJECTION-FRAMEWORK.md](file:///run/media/system/HD2/working%20files/OpenHero/docs/FLASH-MENU-INJECTION-FRAMEWORK.md).

| Prerequisite group | Identifiers | Why custom menus depend on it |
| --- | --- | --- |
| Per-player hooks and custom asset mount | `FA-14`, `FA-15`, `FA-17`, `FA-41` | Custom SWFs and widget manifests must load through `LOCAL_FILES` without global `OnceLock` conflicts or `SCALEFORM_*` static bleed across `Player` instances. |
| AVM1 marshaling and callback dispatch | `FA-01`, `FA-02`, `FA-05`, `FA-10` | Custom menus pass `MovieClip` references, clear empty labels without `"null"`, invoke `ExternalInterface.addCallback`, and queue setup calls before `Stage::Ready`. |
| Dynamic window, menubar, and option registries | `FA-30`, `FA-32`, `FA-33`, `FA-40`, `FA-43` | Custom windows must register dynamically in `Menubar`, `WindowRegistry`, `PreferencesWindow`, and the Escape close stack without `reveal_loaded_panel_windows` or `fix_stretched_edit_texts` mutating their layout. |
| Keyboard, focus, and hit-testing contracts | `FA-24`, `FA-25`, `FA-26`, `FA-35`, `FA-36`, `FA-44`, `IN-01`, `IN-02` | Custom menus need full keyboard navigation, non-blocking clipboard and hit-testing, and background hit-catchers so clicks never leak to the 3D camera. |
| Shared GPU, font, and bridge scaling | `RP-01`, `RP-02`, `RP-07`, `AV-01`, `AV-02`, `BR-01`, `BR-02`, `AS-01`, `AS-02` | Hosting custom menus alongside 42+ game movies requires shared `Descriptors`, shared `SwfFontCache`, `O(1)` query dispatch, and zero-cost hidden menus. |

---

## Failure catalog for AVM1, AVM2, and Scaleform host bridge

### FA-01 MovieClip values drop to Null in Value conversion

| Field | Detail |
| --- | --- |
| Severity | Critical (Menu injection prerequisite) |
| Location | [external.rs](file:///run/media/system/HD2/working%20files/OpenHero/third_party/ruffle/core/src/external.rs#L135) |

`Value::from_avm1` matches `Avm1Value::MovieClip(_)` directly to `Value::Null`. Any `ExternalInterface.call` argument or callback return value that passes a `MovieClip` reference silently arrives as `null` in Rust, which blocks custom menus that pass clip references or container targets to host handlers. Remediation converts `Avm1Value::MovieClip(mc)` to its target path string via `mc.path()` or adds a typed clip-path variant to `Value`.

### FA-02 Blank strings coerce to null in callbacks and non-Scaleform calls

| Field | Detail |
| --- | --- |
| Severity | Critical (Menu injection prerequisite) |
| Location | [external.rs](file:///run/media/system/HD2/working%20files/OpenHero/third_party/ruffle/core/src/external.rs#L170-L189), [external.rs](file:///run/media/system/HD2/working%20files/OpenHero/third_party/ruffle/core/src/external.rs#L297), [external_interface.rs](file:///run/media/system/HD2/working%20files/OpenHero/third_party/ruffle/core/src/avm1/globals/external_interface.rs#L95-L99) |

`Value::into_avm1` converts empty or whitespace strings into `"null"` whenever `swf_version() < 9`. `Callback::call` still calls `into_avm1` instead of `into_avm1_direct`, and `ExternalInterface::call` only uses `into_avm1_direct` when `SCALEFORM_LOAD_ORDER` is enabled. Returning `""` or `" "` from an `ExternalInterface` callback or from a movie without `SCALEFORM_LOAD_ORDER` renders `"null"` inside text fields and breaks empty label clears in custom menus. Remediation routes both `Callback::call` and Scaleform-mode `ExternalInterface::call` through `into_avm1_direct` unconditionally.

### FA-03 Inconsistent AVM1 path resolution and missing intermediate object creation

| Field | Detail |
| --- | --- |
| Severity | High |
| Location | [external.rs](file:///run/media/system/HD2/working%20files/OpenHero/third_party/ruffle/core/src/external.rs#L514-L536), [external.rs](file:///run/media/system/HD2/working%20files/OpenHero/third_party/ruffle/core/src/external.rs#L1798-L1834) |

`avm1_object_at_path` starts at `_global` unless the path begins with `_root` or `_global`. By contrast, `set_avm1_variable_path` starts at `_root`, strips `_root.` or `_level0.`, and returns `false` if any intermediate object does not exist. Calling `FlashHud::set` on a `_level0.` path fails, and `fscommand("setVarAndCache", ...)` silently drops writes when a parent namespace object is not yet initialized. Remediation unifies path resolution into one helper that handles `_root`, `_level0`, and `_global` consistently and optionally creates missing intermediate `Object`s in `set_avm1_variable_path`.

### FA-05 Host cannot invoke ExternalInterface callbacks registered by ActionScript

| Field | Detail |
| --- | --- |
| Severity | High (Menu injection prerequisite) |
| Location | [external_interface.rs](file:///run/media/system/HD2/working%20files/OpenHero/third_party/ruffle/core/src/avm1/globals/external_interface.rs#L51-L72), [external.rs](file:///run/media/system/HD2/working%20files/OpenHero/third_party/ruffle/core/src/external.rs#L288-L330), [lib.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/lib.rs#L1726-L1810) |

`ExternalInterface.addCallback` stores callbacks in `ExternalInterface::callbacks` and `ExternalInterface::get_callback` exists, but neither `FlashHud` nor `HudThread` exposes a method to invoke registered callbacks. A custom injected SWF that uses standard `ExternalInterface.addCallback("onCustomEvent", this, handler)` cannot receive calls from Rust. Remediation adds `FlashHud::call_external_callback(&mut self, name: &str, args: Vec<Value>) -> Option<Value>` and a matching `HudThread` command that dispatches through `ctx.external_interface.get_callback(name)`.

### FA-06 Silent argument coercion failures and unchecked float-to-integer casts

| Field | Detail |
| --- | --- |
| Severity | High |
| Location | [bridge.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/bridge.rs#L155-L237), [gets_ability.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/ext/gets_ability.rs#L9-L15), [gets_item.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/ext/gets_item.rs#L18-L24) |

`Bridge::answer_call` defines `number` to accept only `Value::Number`, rejecting numeric strings and omitting finiteness and range checks before casting `n as u32` in `getsLocalizedString` and `getsCooldownTimeRemaining`. `arg_u32` in `gets_ability.rs` and `gets_item.rs` also casts `f64 as u32` without checking `*n <= f64::from(u32::MAX)`. Passing a stringified identifier, `NaN`, or a 64-bit node identifier silently saturates to `0` or `u32::MAX` and returns wrong records. Remediation introduces a shared coercion helper that validates finite numbers in `[0.0, f64::from(u32::MAX)]` and parses numeric strings cleanly.

### FA-07 Process-wide static state in companion and alliance query modules

| Field | Detail |
| --- | --- |
| Severity | High |
| Location | [companion.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/ext/companion.rs#L75-L120), [alliance.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/ext/alliance.rs#L120-L135) |

Both `ext::companion` and `ext::alliance` store state in process-wide `OnceLock<RwLock<...>>` statics instead of on `GameData`. Multiple `FlashHud` instances or parallel tests overwrite each other's companion and alliance state, and `Bridge` state diverges from `GameData` across root movie switches. Remediation moves `CompanionHudState` and `AllianceHudState` onto `GameData` and passes `&GameData` into both query handlers.

### FA-08 Static front-end answer overrides leak across root movie switches

| Field | Detail |
| --- | --- |
| Severity | High |
| Location | [front_end.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/front_end.rs#L55-L150), [bridge.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/bridge.rs#L152-L154) |

`front_end.rs` stores `ANSWERS`, `ANSWERER`, `FRONT_END`, and `ROOT` in process-wide `Mutex` statics. `Bridge::answer_call` checks `front_end::host_answer` before any `ui_hud` handler, and `ChangeRoot` never clears `ANSWERS` or `ANSWERER`. Stale character-select or custom-menu answers can shadow `GameData` after transitioning to `ui_hud`. Remediation scopes `ANSWERS` and `ANSWERER` to `Bridge` or `GameData` and clears front-end overrides whenever `ChangeRoot` switches to `HUD_ROOT`.

### FA-09 Hardcoded zero return for getsScreenWidth and getsScreenHeight

| Field | Detail |
| --- | --- |
| Severity | Medium |
| Location | [gets_general.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/ext/gets_general.rs#L310-L311) |

`ext::gets_general::handle_default` returns `Value::Number(0.0)` for both `getsScreenWidth` and `getsScreenHeight`. Any game panel or custom injected menu that queries these functions for layout receives zero and collapses its geometry. Remediation answers `getsScreenWidth` and `getsScreenHeight` in `Bridge::answer_call` from the active HUD viewport dimensions.

### FA-10 Direct calls and variable sets bypass the loading stage queue

| Field | Detail |
| --- | --- |
| Severity | Medium (Menu injection prerequisite) |
| Location | [lib.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/lib.rs#L1726-L1801), [lib.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/lib.rs#L1021-L1035) |

`FlashHud::invoke` and `FlashHud::invoke_function` queue calls into `self.queued` while `stage != Stage::Ready`. However, `FlashHud::call`, `FlashHud::set`, and `FlashHud::set_options` execute immediately or drop the call before `Stage::Ready`. Initializing a custom menu through `HudThread::call` or `HudThread::set_variable` during startup fails silently because the target AVM1 object does not exist yet. Remediation queues `Command::Call` and `Command::Set` inside `FlashHud::queued` until `Stage::Ready` is reached.

### FA-11 Re-entrant ExternalInterface calls panic on RefCell borrow_mut

| Field | Detail |
| --- | --- |
| Severity | Medium |
| Location | [bridge.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/bridge.rs#L107-L150), [bridge.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/bridge.rs#L622-L625) |

`Game::call_method` holds `self.0.borrow_mut()` on `Rc<RefCell<Bridge>>` across the entire `Bridge::answer` call. If a host handler triggers a nested `ExternalInterface.call` or `fscommand("setVarAndCache")` synchronously inside `UpdateContext`, `RefCell::borrow_mut` panics with `BorrowMutError`. Remediation moves mutable `Bridge` fields behind interior locks or drops the borrow before invoking any callback that can re-enter ActionScript.

### FA-12 Unbounded Bridge command vectors and ignored commands in secondary movies

| Field | Detail |
| --- | --- |
| Severity | Medium |
| Location | [bridge.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/bridge.rs#L47), [ext/mod.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/ext/mod.rs#L20-L28), [nameplates.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/nameplates.rs#L89-L115), [space_overlay.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/space_overlay.rs#L60-L89) |

`ext::should_forward_command` appends every `cmd*` call to `bridge.commands` with no capacity cap, while `NameplateExternal` and `SpaceOverlayExternal` bypass `Bridge` and silently ignore all `cmd*` calls. A paused host or misbehaving movie can grow `bridge.commands` without bound. Remediation caps `bridge.commands` at 4,096 entries (logging an overflow warning) and forwards `cmd*` calls from secondary movies when appropriate.

### FA-13 Hardcoded invoke_table list blocks custom variable-mutating functions

| Field | Detail |
| --- | --- |
| Severity | Low |
| Location | [invoke_table.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/invoke_table.rs#L10-L114) |

`mutates_variables` is a static 98-entry string match extracted from `ui_hud.swf`. A custom injected menu or future game patch that defines a new `as.InvokeFunctions` method is routed through `dispatchInvokeEvent` unless the host explicitly calls `HudThread::invoke_function`. Remediation checks whether `api.invokes.invokeFunctions[name]` exists as an AVM1 function or supports runtime registration of additional function names.

---

## Failure catalog for movie lifecycle, loading, and asset resolution

### FA-14 Process-wide OnceLock hooks prevent reloading GameData or swapping installs

| Field | Detail |
| --- | --- |
| Severity | Critical (Menu injection prerequisite) |
| Location | [lib.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/lib.rs#L472), [lib.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/lib.rs#L2122-L2148) |

`FlashHud::new_internal` stores the first `GameData` inside `static HOOKED: OnceLock<Arc<GameData>>` and binds process-wide `LOCAL_FILES`, `TEXT_TRANSLATOR`, and `IMAGE_PROVIDER` closures to that single instance. Creating a second `FlashHud` or running tests against different installs silently ignores the new `Install`, and custom menu providers cannot swap or layer assets per movie instance. Remediation moves all three hooks from global `OnceLock` statics onto per-`Player` `NavigatorBackend` and `ExternalInterfaceProvider` instances.

### FA-15 No custom SWF or asset mount and startup movie cache is wiped on Ready

| Field | Detail |
| --- | --- |
| Severity | Critical (Menu injection prerequisite) |
| Location | [lib.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/lib.rs#L724), [lib.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/lib.rs#L2124-L2133), [game/mod.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/game/mod.rs#L425-L485), [game/mod.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/game/mod.rs#L509-L519) |

`GameData::movie` only reads `.gfx` files from `tor_vfs::Install` under `/resources/gfx/gfx_production/`, and `clear_startup_caches()` empties `self.movies` and `self.pictures` as soon as `Stage::Ready` is reached. Custom `.swf` or `.gfx` movies from disk, embedded bytes, or mod packages cannot load through `loadMovie` or `MovieClipLoader.loadClip`, and lazy panels opened after `Stage::Ready` suffer a synchronous `.tor` read and conversion stall. Remediation adds a custom movie and asset overlay map on `GameData` checked before `.tor` archives and replaces the full cache wipe with a bounded LRU cache.

### FA-16 Disk SWF cache ignores atlas texture changes and convert skips Scaleform tags

| Field | Detail |
| --- | --- |
| Severity | High |
| Location | [game/mod.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/game/mod.rs#L213-L233), [game/mod.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/game/mod.rs#L456-L480), [convert.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/convert.rs#L65-L95) |

`swf_cache_path` hashes only the raw `.gfx` bytes and ignores `.dds` texture atlases referenced by tag `1009`. Additionally, `convert::convert` strips only tags `1000`, `1008`, `1009`, and `9`, passing Scaleform tags `1002` through `1007` and `1010` straight to Ruffle. Modding a `bwa_uitexture_*.dds` atlas without modifying the `.gfx` file serves stale baked bitmaps from `~/.cache/openhero/swf-v1/`, and unhandled Scaleform tags emit parse warnings. Remediation includes the hashes or fingerprints of referenced `.dds` files in the SWF cache key and strips or translates unsupported Scaleform tags in `convert`.

### FA-17 Synchronous local ImportAssets clears imports and collides in shared symbol lookup

| Field | Detail |
| --- | --- |
| Severity | High (Menu injection prerequisite) |
| Location | [movie_clip.rs](file:///run/media/system/HD2/working%20files/OpenHero/third_party/ruffle/core/src/display_object/movie_clip.rs#L819-L850), [library.rs](file:///run/media/system/HD2/working%20files/OpenHero/third_party/ruffle/core/src/library.rs#L460-L472), [movie_clip.rs](file:///run/media/system/HD2/working%20files/OpenHero/third_party/ruffle/core/src/avm1/globals/movie_clip.rs#L800-L820) |

`movie_clip.rs` runs local `file://` `ImportAssets` preloading synchronously for up to `100_000` iterations and then calls `clear_imports()`. When `attachMovie` misses in the clip's own library and `_root`, `instantiate_by_export_name_any` scans `known_movies()` in arbitrary order. If a custom SWF exports a common name such as `"Button"`, `"Window"`, or `"Icon"`, `instantiate_by_export_name_any` can spawn the wrong movie's symbol. Remediation resolves `attachMovie` through the requesting movie's explicit `ImportAssets` and `ImportAssets2` chain before falling back to `instantiate_by_export_name_any` and namespaces custom menu exports.

### FA-18 Live RTT BitmapData entries leak in ExternalInterface when clips unload without dispose

| Field | Detail |
| --- | --- |
| Severity | High |
| Location | [external.rs](file:///run/media/system/HD2/working%20files/OpenHero/third_party/ruffle/core/src/external.rs#L365-L426), [bitmap_data.rs](file:///run/media/system/HD2/working%20files/OpenHero/third_party/ruffle/core/src/avm1/globals/bitmap_data.rs#L1338-L1406) |

`ExternalInterface::rtt_bitmaps` holds strong GC-traced `BitmapData<'gc>` references and removes entries only when `b.disposed()` returns `true`. When a panel or custom menu displaying `img://rtt_*` closes without calling `bitmapData.dispose()` in ActionScript, the `BitmapData` remains rooted forever and `LiveBlitter::draw` keeps rendering into dead offscreen textures every frame. Remediation tracks owning clip liveness or weak GC references and prunes stale `rtt_bitmaps` entries on panel unload.

### FA-19 LiveBlitter evicts cached target views across multiple RTT addresses every frame

| Field | Detail |
| --- | --- |
| Severity | High |
| Location | [live_image.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/live_image.rs#L156-L166), [lib.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/lib.rs#L1376-L1404) |

`FlashHud::draw_live_images` calls `blitter.draw(&image.texture, &targets)` once per `LiveImage` address. Inside `draw()`, `self.cached_targets.retain(...)` deletes all cached `TextureView`s belonging to every other `LiveImage` address. Whenever two or more `img://rtt_*` textures are active in the same frame, `LiveBlitter` destroys and recreates `TextureView`s on every draw. Remediation caches target views in a bounded map keyed by texture handle and prunes only disposed textures.

### FA-20 Font library is not cached across secondary movies and TTF extraction lacks kerning and wide Unicode ranges

| Field | Detail |
| --- | --- |
| Severity | Medium |
| Location | [game/mod.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/game/mod.rs#L487-L496), [ttf.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/ttf.rs#L279-L310), [ttf.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/ttf.rs#L582-L583) |

`GameData::font_library()` converts `swtor_fonts.gfx` from scratch on every call. Inside `ttf.rs`, `build_os2` hardcodes `usFirstCharIndex = 0x0020` and `usLastCharIndex = 0x00FF`, `build_cmap` drops code points at or above `0xFFFF`, and `encode_ttf` ignores `font.layout.kerning`. Secondary movies re-convert `swtor_fonts.gfx` when `font_swf` is omitted, and Bevy UI text using `SWTOREuro` has no kerning and misreports non-Latin-1 coverage. Remediation caches converted `swtor_fonts` bytes in a `OnceLock` on `GameData`, computes OS/2 character bounds from actual glyph codes, and emits a `kern` table when kerning pairs exist.

### FA-21 Colour table fallback scans all PBUK buckets synchronously

| Field | Detail |
| --- | --- |
| Severity | Medium |
| Location | [game/mod.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/game/mod.rs#L1098-L1122) |

`GameData::colour_object` tries `699.bkt` and otherwise iterates `self.install.sweep_order()`, decoding buckets synchronously on the HUD thread. `Bridge::colours` and `NameplateBridge::colours` cache the result separately. If a patch moves `guiColorTablePrototype` out of bucket 699, every `ChangeRoot` and `NameplateMovie` startup stalls scanning hundreds of `.bkt` files. Remediation caches the resolved `colour_table` inside a `OnceLock<Vec<String>>` on `GameData`.

### FA-22 Uncompressed-only PVR decoder and permanent None caching in ImageCache

| Field | Detail |
| --- | --- |
| Severity | Medium |
| Location | [game/images.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/game/images.rs#L172-L315), [game/mod.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/game/mod.rs#L123-L148) |

`decode_pvr` supports only uncompressed RGBA8888, BGRA8888, RGB888, and L8 formats. `ImageCache` uses an `O(N)` linear scan for LRU eviction and stores `None` for missing `img://` paths. Compressed `.pvr` textures fail silently, and requesting a custom menu icon before the host registers it causes `ImageCache` to return `None` until 512 other images evict that slot. Remediation stops caching `None` in `ImageCache` (or invalidates on custom asset registration) and logs unsupported compressed `.pvr` pixel formats.

---

## Failure catalog for threading, synchronization, and error handling

### FA-23 Unbounded command channels and synchronous Drop join deadlock risk

| Field | Detail |
| --- | --- |
| Severity | Critical |
| Location | [thread.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/thread.rs#L197), [thread.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/thread.rs#L219), [thread.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/thread.rs#L809-L819) |

`HudThread` creates unbounded `std::sync::mpsc::channel()` queues for both `commands` and `np_commands`, and `HudThread::drop` calls `handle.join()` synchronously on both worker threads. If a worker stalls on disk I/O, clipboard subprocesses, or slow ActionScript while Bevy keeps sending `Draw`, `Mouse::Move`, and `DynamicImage` commands, memory grows without bound and shutdown hangs the Bevy main thread indefinitely. Remediation coalesces high-frequency commands through atomic or slot state, bounds the command channels, and guards shutdown joins with a timeout.

### FA-24 Synchronous wl-paste blocks HUD thread and wl-copy leaks unjoined threads

| Field | Detail |
| --- | --- |
| Severity | Critical (Menu injection prerequisite) |
| Location | [backends.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/backends.rs#L76-L133) |

`SwtorUiBackend::clipboard_content` spawns `wl-paste` and blocks the HUD worker thread for up to 150 ms while `player.lock()` is held. `set_clipboard_content` spawns a detached thread running `wl-copy` on every copy. Both hardcode Wayland CLI utilities, so pasting stalls the HUD thread and times out `hits_stage()` on Wayland while failing silently on X11, Windows, and macOS. Remediation replaces subprocess spawning with a cross-platform clipboard bridge serviced asynchronously from the Bevy window thread.

### FA-25 Synchronous main-thread waits in hits_stage, inspect_ui, and wait_nameplates_handled

| Field | Detail |
| --- | --- |
| Severity | Critical (Menu injection prerequisite) |
| Location | [thread.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/thread.rs#L422-L460), [thread.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/thread.rs#L797-L804), [input.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/flash/input.rs#L362), [render.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/flash/render.rs#L593) |

`hits_stage()` blocks the Bevy main thread for up to 2 ms waiting on `Command::HitsStage`, `inspect_ui()` blocks up to 2 seconds, and `show_nameplates()` blocks `PostUpdate` for up to 6 ms on a `Condvar`. When the HUD thread is mid-draw (6 to 12 ms), `hits_stage()` times out and falls back to the 1-frame-stale `cursor_over`, letting clicks on newly opened menus pass through to the 3D world. Remediation publishes a lock-free Z-ordered hit-test rectangle list after each frame and replaces blocking nameplate waits with non-blocking frame takes.

### FA-26 Text focus cleared on KeyDown before KeyUp or AS2 onKeyDown completes

| Field | Detail |
| --- | --- |
| Severity | High (Menu injection prerequisite) |
| Location | [thread.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/thread.rs#L682-L699), [thread.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/thread.rs#L1049-L1064) |

`HudThread::run` calls `hud.blur_text()` immediately after `hud.key(KeyInput::Down(Enter | Escape))` whenever `was_typing` was true. Chat inputs and custom menus that read `Selection.getFocus()` inside `onKeyUp` or delayed `Key` listeners lose focus prematurely on `KeyDown`. Remediation defers `blur_text()` until `KeyInput::Up(Enter | Escape)` or allows ActionScript's `Selection.setFocus(null)` to control focus release.

### FA-27 Silent mutex poison swallowing and resize DrawTarget race

| Field | Detail |
| --- | --- |
| Severity | High |
| Location | [lib.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/lib.rs#L661-L678), [thread.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/thread.rs#L1245-L1265), [render.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/flash/render.rs#L425-L439) |

Every `FlashHud` method uses `if let Ok(mut player) = self.player.lock()` or `.ok()?`, silently hiding a poisoned mutex. Separately, `render::resize` clears `draw_target` (`*target = None`) while `HudThread::run` can already have cloned the old target and be rendering into it with `in_image: true`. A panic inside Ruffle freezes the HUD with `Status::failed == None`, and a resize race can display a blank frame. Remediation propagates mutex poison errors into `Status::failed` and tags `DrawTarget` with a monotonic `(width, height, generation)` checked by `swap_hud_gpu_texture`.

### FA-28 ChangeRoot drops host state and ignores reopen failures

| Field | Detail |
| --- | --- |
| Severity | Medium |
| Location | [thread.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/thread.rs#L1098-L1126) |

`Command::ChangeRoot` replaces `hud` with `FlashHud::reopen_root_with_scale`, replaying only `global_scale` and `last_menubar`, and logs reopen errors only to `stderr`. Switching roots resets `Bridge` state (`options`, profile edits, pending commands), and a failed switch leaves the old root active without reporting an error. Remediation writes reopen failures into `Status::failed` and clears stale `latest_gpu` and `outbox` slots on root switch.

### FA-29 DynamicImage deduplication does not span queued_cmd across ticks

| Field | Detail |
| --- | --- |
| Severity | Medium |
| Location | [thread.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/thread.rs#L943-L983) |

`HudThread::run` deduplicates `Command::DynamicImage` within one `try_recv()` drain, but `queued_cmd` from `recv_timeout` holds only a single command across loop boundaries, permitting redundant texture uploads when an image arrives as `recv_timeout` wakes. Remediation stores pending dynamic images in a per-address `HashMap<String, Image>` slot on `HudThread` instead of pushing raw image buffers through the command channel.

---

## Failure catalog for input, focus, layout, and compositing

### FA-30 Hardcoded panel, menubar, and toggle registries block custom injected menus

| Field | Detail |
| --- | --- |
| Severity | Critical (Menu injection prerequisite) |
| Location | [menubar.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/menubar.rs#L12-L86), [lib.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/lib.rs#L219-L224), [input.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/flash/input.rs#L365-L431), [commands.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/flash/commands.rs#L1373-L1398), [commands.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/flash/commands.rs#L1611-L1735) |

`MenubarCategory` is a fixed 7-variant enum backed by `[bool; 7]` and `[Vec<String>; 7]` arrays, `ALL_MENU_ITEMS` is a `const` slice, `PANEL_EVENTS` is a 4-element array, and `Overlay` tracks open windows with hardcoded boolean fields checked in `window_open()`, `escape()`, `cmdOpenHeroPanelClosed`, and `cmdOpenHeroMenubarSelect`. Custom menus cannot register menubar items, free the cursor in `window_open()`, or join the Escape close stack without editing Rust code in four files. Remediation replaces these fixed tables and booleans with a dynamic `WindowRegistry` and dynamic `MenubarRegistry`.

### FA-31 Untyped logical and physical coordinate units across nameplate and dock APIs

| Field | Detail |
| --- | --- |
| Severity | Low |
| Location | [nameplates.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/nameplates.rs#L429-L430), [sync.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/flash/sync.rs#L930-L937), [input.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/flash/input.rs#L241-L270) |

`sync_nameplates` multiplies logical `viewport_pos` by `overlay.size / w.width()` into physical pixels, and `NameplateMovie::sync` divides by `scale_factor` back into logical stage pixels, so there is no double-division bug today. However, all of these functions pass bare `f32` and `f64` numbers without distinct coordinate-space types, making it easy for custom menus to mix physical HUD pixels with logical stage pixels on HiDPI displays (`scale_factor != 1.0`). Remediation introduces distinct `LogicalPx` and `PhysicalPx` wrapper types across `sync_nameplates`, `NameplateMovie::sync`, `prefs_dock_state`, `pointer()`, and `MenuBuilder`.

### FA-32 reveal_loaded_panel_windows forcibly mutates all PanelWindow anchors and ignores non-_newWindows panels

| Field | Detail |
| --- | --- |
| Severity | High (Menu injection prerequisite) |
| Location | [external.rs](file:///run/media/system/HD2/working%20files/OpenHero/third_party/ruffle/core/src/external.rs#L2515-L2630) |

`reveal_loaded_panel_windows` iterates `MainHudLoader.m_mainHudInstance._newWindows` and unconditionally rewrites `m_useGlobalScale = false`, `setAnchorType(ANCHOR_TYPE_EDGE)`, `setAnchorAlignment(ALIGN_CENTERED)`, and `setAnchorOffset(0, 0)` on every window with `window.content.hit`. Windows created outside `_newWindows` receive no `m_dragAreaMC` or `closeWindow` wiring. Custom menus using `PanelWindow` either have their anchors overwritten during the 4-second fixup window or fail to wire dragging and closing. Remediation skips clips tagged with `__ohCustomWindow = true` and adds a dedicated `register_panel_window` helper.

### FA-33 Per-tick GameOptions scan and hardcoded Debug pulldown category ID 99

| Field | Detail |
| --- | --- |
| Severity | High (Menu injection prerequisite) |
| Location | [lib.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/lib.rs#L758-L762), [external.rs](file:///run/media/system/HD2/working%20files/OpenHero/third_party/ruffle/core/src/external.rs#L3265-L3390), [external.rs](file:///run/media/system/HD2/working%20files/OpenHero/third_party/ruffle/core/src/external.rs#L3830-L3930) |

`FlashHud::advance` calls `inject_game_options_save_buttons` on every `Stage::Ready` tick (30 Hz), probing `GameOptions` even when the Escape menu is closed. Separately, `apply_avm1_menubar` hardcodes `m_pulldownType = 99` and `by_cat["99"]` for `m_pulldownDebug`, risking category ID collisions with custom menus or future game updates. Remediation triggers `inject_game_options_save_buttons` only when `onChangedGameOptionsEnabled(true)` is dispatched and allocates custom pulldown category IDs dynamically.

### FA-34 Early return over Bevy docks drops held Flash mouse state

| Field | Detail |
| --- | --- |
| Severity | High |
| Location | [input.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/flash/input.rs#L274-L281) |

When `in_dock && !o.held` is true, `pointer()` sends `Mouse::Leave` and returns early, skipping `world_drop_due` and `game.hud_pointer` updates. Dragging an item from Flash over a docked Bevy panel (`BevyCharSheetRoot`, `MenubarDockRoot`) and releasing can leave `world_drop_due` unserviced or leave `o.held` stuck. Remediation processes `world_drop_due` and button-release cleanup before the `in_dock` early return.

### FA-35 Keyboard forwarder drops navigation, function, modifier, and hotkey KeyDown and KeyUp events

| Field | Detail |
| --- | --- |
| Severity | High (Menu injection prerequisite) |
| Location | [input.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/flash/input.rs#L547-L665) |

`forward_keyboard` translates only `Enter`, `Escape`, and `Tab` into `KeyInput::Down` and `KeyInput::Up`. Navigation keys (`ArrowUp`, `ArrowDown`, `PageUp`, `PageDown`, `Space`), function keys (`F1` through `F12`), modifier keys (`Shift`, `Control`, `Alt`), and letter or number keys never reach Ruffle as key events. Custom menus and game lists relying on `Key.addListener` or `onKeyDown` receive no keyboard navigation. Remediation maps all Bevy `KeyCode`s to Ruffle `KeyDescriptor`s and forwards them whenever a Flash text input or custom menu holds keyboard focus.

### FA-36 Single OverlayNode z-index causes Bevy docks to overlap Flash tooltips and popups

| Field | Detail |
| --- | --- |
| Severity | High (Menu injection prerequisite) |
| Location | [render.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/flash/render.rs#L334-L390), [menubar_ui.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/flash/menubar_ui.rs#L94-L132), [bevy_char_sheet.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/flash/bevy_char_sheet.rs#L80) |

The entire Flash stage renders into one Bevy UI node (`OverlayNode`) at `GlobalZIndex(-1)`, while docked Bevy panels (`MenubarDockRoot`, `IssueReportBtn`, `BevyCharSheetRoot`) render at `GlobalZIndex(20)`. Any Flash tooltip, dropdown menu, Escape menu, or modal dialog opened over a docked Bevy panel is occluded behind the Bevy panel. Remediation hosts custom menus inside Ruffle's shared `DepthManager` stack (eliminating the split) and hides or scissors remaining Bevy docks when a Flash modal opens above them.

### FA-37 Dual-ownership hazard between viewer_hud fallback and Flash HUD

| Field | Detail |
| --- | --- |
| Severity | Medium |
| Location | [apply.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer_hud/src/apply.rs#L30-L72), [docks.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/flash/docks.rs#L12-L23) |

`viewer_hud::apply` controls `Kind::Combat` and `Kind::Defeat` visibility via `model.hide_combat`, while `flash::docks::hide_own_combat_panels` independently forces `Kind::Combat` to `Visibility::Hidden`. Whenever `model.hide_combat` and `overlay.shown` disagree during startup or root changes, both systems fight over visibility in the same frame. Remediation consolidates fallback visibility gating into `model.hide_combat = overlay.shown`.

### FA-38 Secondary movie wrappers lack input, ExternalInterface, and fscommand parity

| Field | Detail |
| --- | --- |
| Severity | Medium |
| Location | [quad.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/quad.rs#L163-L399), [space_overlay.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/space_overlay.rs#L60-L353) |

`ScaleformQuadMovie` registers no `ExternalInterfaceProvider` and no `FsCommandProvider`, and `SpaceOverlayMovie` exposes no `mouse()`, `key()`, or `invoke()` methods and answers only four `gets*` queries. Hosting an interactive custom menu in either wrapper cannot receive input or dispatch commands. Remediation extracts a shared `MovieHost` builder so secondary movies can opt into full `ExternalInterface`, `FsCommand`, and input forwarding.

### FA-39 Uncapped FlytextQueue and per-frame String cloning

| Field | Detail |
| --- | --- |
| Severity | Medium |
| Location | [flytext.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/flytext.rs#L199-L277) |

`FlytextQueue::spawn` has no maximum entry cap, and `FlytextQueue::evaluate()` allocates a new `Vec<EvaluatedFlytext>` and clones `e.text` on every frame. Large area-of-effect combat bursts allocate unbounded entries and per-frame strings. Remediation caps `FlytextQueue` at 64 entries and reuses a persistent evaluation buffer.

### FA-40 Hardcoded OpenHeroOptions stream blocks custom preference pages

| Field | Detail |
| --- | --- |
| Severity | Low (Menu injection prerequisite) |
| Location | [options.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/options.rs#L399-L895) |

`option_description_data` constructs a static flat `Value::List` for the five hardcoded `"OpenHero"` preference pages (`Testing`, `Graphics`, `Camera & Controls`, `Subtitles & Visuals`, and `Menubar`). Custom menus and mods cannot append their own options or pages to `PreferencesWindow` without modifying `options.rs`. Remediation adds an `OptionPageProvider` registry that appends custom pages and routes `cmdSetOptionValue` and `cmdOptionPreChangeCallback` by option ID prefix.

---

## Failure catalog for vendored Ruffle patches

### FA-41 Process-wide static Scaleform switches corrupt concurrent Ruffle Players

| Field | Detail |
| --- | --- |
| Severity | Critical (Menu injection prerequisite) |
| Location | [loader.rs](file:///run/media/system/HD2/working%20files/OpenHero/third_party/ruffle/core/src/loader.rs#L3063-L3128), [blend.rs](file:///run/media/system/HD2/working%20files/OpenHero/third_party/ruffle/render/wgpu/src/blend.rs#L82-L98), [front_end.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/front_end.rs#L276-L310) |

`SCALEFORM_LOAD_ORDER`, `SCALEFORM_VISIBLE_BOUNDS`, `SCALEFORM_VISIBLE_BOUNDS_CLIPS`, `SCALEFORM_ADDITIVE_GROUPS`, `SCALEFORM_MULTIPLY_TO_HOST`, `SCALEFORM_MULTIPLY_TINT`, `SCALEFORM_MULTIPLY_PENDING`, and `SCALEFORM_ADD_KEEPS_ALPHA` are process-wide statics mutated by `front_end::scaleform_switches`. When `bwaui_character_create` runs concurrently with `bwaui_nameplates` or a custom menu `Player`, those flags bleed across every `Player` and renderer in the process. Remediation moves all `SCALEFORM_*` switches onto per-`Player` and per-render-frame configuration structs.

### FA-42 FocusTracker moved heuristic mis-transfers focus across unrelated EditText swaps

| Field | Detail |
| --- | --- |
| Severity | High |
| Location | [focus_tracker.rs](file:///run/media/system/HD2/working%20files/OpenHero/third_party/ruffle/core/src/focus_tracker.rs#L27-L30), [focus_tracker.rs](file:///run/media/system/HD2/working%20files/OpenHero/third_party/ruffle/core/src/focus_tracker.rs#L245-L310), [player.rs](file:///run/media/system/HD2/working%20files/OpenHero/third_party/ruffle/core/src/player.rs#L2063) |

`FocusTracker::moved` queues removed `EditText` instances and `settle_moved` attempts to match them to newly placed `EditText` fields during frame changes. If a custom menu removes a focused `EditText` in the same frame that another panel opens with an `EditText`, `settle_moved` can transfer focus to the wrong input box. Remediation scopes `moved` matching to the same parent `MovieClip` instance and clears unmatched entries at the end of every tick.

### FA-43 fix_stretched_edit_texts mutates scale_x, x, and width on any non-uniformly scaled text

| Field | Detail |
| --- | --- |
| Severity | High (Menu injection prerequisite) |
| Location | [external.rs](file:///run/media/system/HD2/working%20files/OpenHero/third_party/ruffle/core/src/external.rs#L3705-L3791) |

`fix_stretched_edit_texts` walks the entire visible stage and rewrites `dobj.scale_x`, `dobj.x`, and `et.set_width` on any `EditText` whose world matrix has `|m.a / m.d - 1.0| > 0.02`. Custom menus that tween `_xscale` or `_yscale` independently during animations have their text transforms permanently altered mid-animation. Remediation tags already-fixed `EditText` instances, skips clips under `__ohCustomWindow`, and restricts repairs to `Button` and `SWTORButtonBar` tab headers.

### FA-44 mouse_hits_stage misses non-interactive background shapes in custom menus

| Field | Detail |
| --- | --- |
| Severity | High (Menu injection prerequisite) |
| Location | [player.rs](file:///run/media/system/HD2/working%20files/OpenHero/third_party/ruffle/core/src/player.rs#L674-L678) |

`mouse_hits_stage()` checks `context.mouse_data.hovered.is_some() || run_mouse_pick(context, false).is_some()`, which tests only `InteractiveObject` clips that have mouse handlers or `buttonMode`. If a custom menu draws its window background using a plain `Shape` or `MovieClip` without `onPress`, `mouse_hits_stage()` returns `false` and leaks clicks to the 3D camera. Remediation extends `mouse_hits_stage` to test visible top-level window containers and ensures `MenuBuilder` attaches a background hit-catcher (`useHandCursor = false`, empty `onPress`) to every custom window.

### FA-45 Unchecked unwrap in BitmapData.loadBitmap library fallback

| Field | Detail |
| --- | --- |
| Severity | Medium |
| Location | [bitmap_data.rs](file:///run/media/system/HD2/working%20files/OpenHero/third_party/ruffle/core/src/avm1/globals/bitmap_data.rs#L1417) |

When `BitmapData.loadBitmap` falls back to a library `Character::Bitmap`, it executes `bitmap.compressed().decode().unwrap()`. Loading a malformed or unsupported embedded bitmap character in a custom SWF panics the HUD worker thread and poisons the `Player` mutex. Remediation replaces `.unwrap()` with a `let Ok(bitmap) = ... else { return Ok(Value::Undefined); }` guard.

---

## Optimization catalog for rendering and GPU pipeline

### Progress on December 26, 2026

Most findings in the optimization catalogs had landed before this date and their entries below describe the older code. This pass fixed what was left or had gone wrong:

- **`RP-02`, unchanged frames.** `Player::run_frame` asks for a redraw after every timeline step, so `needs_render()` never told a still HUD from a moving one. The renderer now compares each frame's commands with the last ones and leaves out a frame that would draw the same picture, with its copy, dock read and hit-rectangle walk. This covers the HUD, the nameplates and the other hosted movies. Drawing only the changed part of a changed frame is still open.
- **`RP-01`, dynamic quality.** The switch to `StageQuality::Low` relied on the same flag, so the HUD went to `Low` after three frames and stayed there. It now follows changed pictures: `Low` after 500 ms of continuous change, `High` again 150 ms after the last one. Later the drop was limited to GPUs that need it: `GpuClock` times the draws, and the quality drops only when a typical one takes over 3 ms, or when the device has no timestamps.
- **`RP-03`, nameplate wait.** `show_nameplates` slept in 0.2 ms steps for up to 3 ms, the full 3 ms when the plates produced no frame. It now waits for the nameplate thread's own signal, still 3 ms at most.
- **`RP-04`, idle rate.** A HUD that got no command for 500 ms was not drawn at all, so an animation that ran by itself stood still. It is now looked at ten times a second and returns to its full rate at the first changed picture.
- **`UI-05`, dock reads.** The dock is no longer read again after each drawn frame while no docked window is open.

`crates/flash_hud/src/redraw_tests.rs` checks the first two on a small generated movie. None of it has been timed or looked at with SWTOR's own movies on a real graphics card.

### RP-01 Default High stage quality forces 4x MSAA on every full-window HUD redraw

| Field | Detail |
| --- | --- |
| Impact | High (Low complexity) |
| Location | [lib.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/lib.rs#L2125-L2135) |

`hud_quality()` defaults to `StageQuality::High`, which allocates 4x MSAA render targets and performs full-resolution 4x MSAA resolves (up to 3840x2160 at 4K) on every dirty frame. Every custom menu containing vector text or shapes multiplies MSAA fill-rate and VRAM consumption under this default. As `lib.rs` notes, blindly defaulting to `StageQuality::Low` makes 12-pixel text read poorly (for example, `"Sith"` renders like `"6ith"`). Remediation enables `cacheAsBitmap` on static vector panels so they composite as crisp textured quads without per-frame MSAA, or adds dynamic quality switching that lowers MSAA during continuous motion and restores `StageQuality::High` when idle.

### RP-02 Full-stage redraws with zero dirty-rect or damage tracking

| Field | Detail |
| --- | --- |
| Impact | High (Medium to high complexity) |
| Location | [player.rs](file:///run/media/system/HD2/working%20files/OpenHero/third_party/ruffle/core/src/player.rs#L2121), [backend.rs](file:///run/media/system/HD2/working%20files/OpenHero/third_party/ruffle/render/wgpu/src/backend.rs#L563-L640) |

Whenever `player.needs_render` is true, Ruffle walks the entire display tree, builds a complete `CommandList`, clears the full-window render target, and re-renders every visible element across all 42+ loaded sub-movies. Without partial redraws or bitmap caching, one animated custom menu forces a full redraw of the entire game HUD. Remediation enables `cacheAsBitmap` on static container `MovieClip`s (window chrome, borders, static action bars) and adds bounding-box damage tracking with scissor-rect partial redraws (`RenderTargetMode::Existing`) in Ruffle's `TextureTarget` path.

### RP-03 Synchronous 6 ms blocking wait for nameplates on main thread

| Field | Detail |
| --- | --- |
| Impact | High (Low to medium complexity) |
| Location | [render.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/flash/render.rs#L593), [thread.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/thread.rs#L463-L485) |

`show_nameplates` runs in `PostUpdate` and calls `wait_nameplates_gpu_frame(Duration::from_millis(6))`, blocking Bevy's main thread on a `Condvar` while the nameplate thread syncs, ticks, and renders. Remediation replaces the blocking wait with non-blocking `take_nameplates_gpu_frame()` or dispatches nameplate projection earlier in `Update` so rendering overlaps with Bevy's remaining frame work. No custom menu may ever block Bevy's main thread waiting on a Flash render.

### RP-04 request_frame wakes HUD thread every game frame and bypasses 30 Hz render cap

| Field | Detail |
| --- | --- |
| Impact | High (Low complexity) |
| Location | [render.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/flash/render.rs#L630-L638), [thread.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/thread.rs#L365-L367), [thread.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/thread.rs#L1381-L1391) |

`show()` calls `overlay.thread.request_frame()` on every Bevy frame (60 to 120+ Hz), waking the HUD thread even when idle. While `active_render` is true (during cooldowns, casts, or 500 ms after input), `draw_requested` forces `render_due` to return `true` on every game frame, bypassing `FRAME_INTERVAL` (16 ms) and `TICK_GAP_MIN` (33 ms). Remediation sends `Command::Draw` only when a live GPU preview or unconsumed discrete input needs an immediate frame, and gates `render_due` on `last_frame.elapsed() >= FRAME_INTERVAL` unless `discrete_event` fired.

### RP-05 Per-frame DrawTarget clones and LiveImage Vec rebuilds during render prepare

| Field | Detail |
| --- | --- |
| Impact | Medium (Low complexity) |
| Location | [render.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/flash/render.rs#L115-L190) |

Every frame in `RenderSystems::Prepare`, `swap_hud_gpu_texture` locks `bridge.state`, `draw_target`, and `nameplates_draw_target`, cloning `wgpu::Texture` and `TextureView` handles even when the target image has not changed, and clears and rebuilds `live_slot`. Remediation caches the last published `(AssetId<Image>, width, height)` in `SharedHudGpuState` and publishes `DrawTarget` or `LiveImage` updates only when the underlying asset, size, or preview frame changes.

### RP-06 LiveBlitter draw submits separate command buffers and redraws unchanged previews

| Field | Detail |
| --- | --- |
| Impact | Medium (Low complexity) |
| Location | [live_image.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/live_image.rs#L152-L221), [lib.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/lib.rs#L1333-L1362) |

`draw_live_images` calls `blitter.draw()` once per `LiveImage`, allocating a separate `CommandEncoder`, clearing the target with `LoadOp::Clear`, calling `queue.submit()`, and unconditionally calling `player.request_render()`. Remediation batches all `LiveImage` blits into a single `CommandEncoder` and `queue.submit()`, switches to `LoadOp::DontCare` because the fullscreen triangle overwrites every pixel, and skips `draw_live_images` when the preview texture has not changed.

### RP-07 Duplicate wgpu Device, Descriptors, and GpuBlitter instances across movie hosts

| Field | Detail |
| --- | --- |
| Impact | Medium (Low to medium complexity) |
| Location | [quad.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/quad.rs#L191-L214), [quad.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/quad.rs#L334-L354), [nameplates.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/nameplates.rs#L210-L275), [space_overlay.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/space_overlay.rs#L165-L210), [space_overlay.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/space_overlay.rs#L332-L355) |

`ScaleformQuadMovie`, `NameplateMovie`, and `SpaceOverlayMovie` each create their own `Descriptors` and `GpuBlitter` (allocating two ping-pong output textures each), and `ScaleformQuadMovie::render_to_gpu` and `SpaceOverlayMovie::render_to_gpu` call `player.render()` without checking `player.needs_render()`. Remediation shares one `Arc<Descriptors>` across all `Player` instances on the shared GPU, gates every render path on `player.needs_render()`, and renders directly into a host `DrawTarget`.

### RP-08 Minimap re-renders 65,536 pixels on CPU when only player facing changes

| Field | Detail |
| --- | --- |
| Impact | Medium (Low complexity) |
| Location | [panels_sync.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/flash/panels_sync.rs#L1272-L1295), [maps.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/flash/maps.rs#L553-L602) |

Turning the camera in place triggers `render_minimap()`, which allocates a 262 KB `Vec<u8>`, bilinearly samples 65,536 texels on CPU, sends the buffer over `mpsc`, and re-uploads it to Ruffle even though the minimap is north-up and only `setPlayerRotationY` changed. Remediation triggers `render_minimap()` only when position, zoom, or map page changes and reuses a scratch `Vec<u8>` buffer.

---

## Optimization catalog for simulation and AVM tick overhead

### AV-01 inject_game_options_save_buttons allocates Avm1Activation and 8 AvmStrings every Ready tick

| Field | Detail |
| --- | --- |
| Impact | High (Low complexity) |
| Location | [lib.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/lib.rs#L738-L743), [external.rs](file:///run/media/system/HD2/working%20files/OpenHero/third_party/ruffle/core/src/external.rs#L3830-L3950) |

Every `Stage::Ready` tick (~30 Hz), `advance()` calls `inject_game_options_save_buttons`, allocating an `Avm1Activation` and eight GC `AvmString`s even when the Escape menu is closed or already injected. Remediation runs this injection only when `onChangedGameOptionsEnabled(true)` is dispatched and stops polling it every tick.

### AV-02 fix_stretched_edit_texts walks full stage and allocates a Vec per container twice per tick and draw

| Field | Detail |
| --- | --- |
| Impact | High (Low complexity) |
| Location | [external.rs](file:///run/media/system/HD2/working%20files/OpenHero/third_party/ruffle/core/src/external.rs#L3706-L3800), [lib.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/lib.rs#L761), [lib.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/lib.rs#L1745), [lib.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/lib.rs#L1770), [lib.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/lib.rs#L1815) |

During the 4-second `panel_fixup_until` window, `fix_stretched_edit_texts` runs in both `advance()` and `render_*()` and collects `container.iter_render_list().collect::<Vec<_>>()` for every container on the stage, allocating hundreds of temporary vectors per sweep. Remediation iterates `iter_render_list()` directly without collecting, runs only in `advance()`, and scopes the walk to the newly opened legacy panel clip so custom menus pay zero traversal cost.

### AV-03 prefs_dock_state triggered on every pointer_moved tick

| Field | Detail |
| --- | --- |
| Impact | Medium (Low complexity) |
| Location | [thread.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/thread.rs#L1344-L1355), [external.rs](file:///run/media/system/HD2/working%20files/OpenHero/third_party/ruffle/core/src/external.rs#L1034-L1200) |

`thread.rs` runs `hud.prefs_dock_state()` on every tick where `pointer_moved` is true, allocating an `Avm1Activation` and walking the stage render list even when neither `PreferencesWindow` nor `CharacterSheet` is open. Remediation polls `prefs_dock_state()` on `pointer_moved` only while `dock_state.open || dock_state.char_sheet_open` is true, relying on `discrete_event` and the 150 ms fallback otherwise.

### AV-04 Nameplate thread wakes at 62.5 Hz even when idle

| Field | Detail |
| --- | --- |
| Impact | Medium (Low complexity) |
| Location | [thread.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/thread.rs#L845-L985) |

`run_nameplates` waits on `commands.recv_timeout(FRAME_INTERVAL)` (16 ms) even when no nameplates are active or dirty, and ticks faster than `bwaui_nameplates.gfx`'s authored 24 fps rate (41.6 ms). Remediation blocks on `commands.recv()` when `!np.has_active() && !np.is_dirty()` and uses a 41 ms timeout while active.

### AV-05 Fifteen systems still chained sequentially in FlashSet

| Field | Detail |
| --- | --- |
| Impact | Medium (Low complexity) |
| Location | [mod.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/flash/mod.rs#L647-L663) |

All 15 Flash sync, portrait, render, and dock systems in `FlashSet` are chained with `.chain()`, forcing Bevy to execute them serially on one thread. Remediation unchains the independent sync systems (`sync::send`, `panels_sync::sync_panels`, `death_window::sync`, `holocom::sync`, `loot_ui::sync`, `vendor::sync`, `mission_reward::sync`, `portraits::update_portraits`) so they run in parallel before `render::show`, with `docks::*` ordered after `render::show`.

### AV-06 Fallback HUD build and apply run every frame while Flash preferences or dialogs are open

| Field | Detail |
| --- | --- |
| Impact | Low (Low complexity) |
| Location | [hud_bridge.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/hud_bridge.rs#L1265-L1315), [apply.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer_hud/src/apply.rs#L14-L250) |

`covered` in `hud_bridge.rs` evaluates to `false` whenever `g.flash_prefs_open` or `g.talk.is_some()` is true, running `build_hud` (60+ string allocations) and `hud::apply` every frame even when the Bevy fallback HUD is hidden and `Model` is unchanged. Remediation includes `g.flash_prefs_open` in `covered` when Bevy's own menu is closed and dirty-checks `Model` before calling `hud::apply`.

---

## Optimization catalog for Rust and Flash bridge and data conversion

### BR-01 Item and ability query handlers lock mutexes and clone structs before matching method names

| Field | Detail |
| --- | --- |
| Impact | High (Very low complexity) |
| Location | [gets_item.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/ext/gets_item.rs#L122-L126), [gets_ability.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/ext/gets_ability.rs#L58) |

Both handlers call `game.item(id)` or `game.ability(id)` (locking a `Mutex<HashMap<..>>` and cloning an entire struct with multiple `String`s) before matching `name`. Every unrelated query that falls through `ext::dispatch_query` pays wasted mutex locks and deep clones. Remediation dispatches by method prefix or matches `name` before performing any `GameData` lookup.

### BR-02 GameData getters deep-clone Ability, ItemEntry, MissionEntry, and Vecs on every query

| Field | Detail |
| --- | --- |
| Impact | High (Low complexity) |
| Location | [game/mod.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/game/mod.rs#L720-L780) |

ActionScript issues 5 to 15 separate `ExternalInterface` calls per item or ability slot to read individual fields, and each call locks `GameData` and deep-clones the full `ItemEntry`, `Ability`, or `MissionEntry` struct. Remediation stores `Arc<Ability>`, `Arc<ItemEntry>`, and `Arc<MissionEntry>` in `GameData` or exposes closure readers (`with_ability(id, f)`) that read a single field while holding the lock briefly with zero string clones.

### BR-03 send_effects clears both trays and re-allocates all effect strings on any change

| Field | Detail |
| --- | --- |
| Impact | Medium (Low complexity) |
| Location | [sync.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/flash/sync.rs#L826-L876) |

Whenever `unit.effects != old.effects`, `send_effects` clears both positive and negative trays and converts every effect's `Arc<str>` fields back to `String` via `thread.set_effect(...)`. Remediation stores `Arc<str>` inside `flash_hud::game::Effect` and sends `set_effect` only for newly added effects.

### BR-04 flash_feed and sync_nameplates perform per-frame allocations even when world state is unchanged

| Field | Detail |
| --- | --- |
| Impact | Medium (Low to medium complexity) |
| Location | [hud_bridge.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/hud_bridge.rs#L278-L799), [sync.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/flash/sync.rs#L878-L1070) |

`flash_feed` allocates effect vectors, name strings, `g.bar.clone()`, and proc lists every frame even when the simulation has not changed. `sync_nameplates` allocates four hash maps and sets every frame, runs collision raycasts for every visible NPC every frame, and clones `Vec<NameplateEntry>` whenever any plate moves by 1 pixel. Remediation compares `bar_key` by slice without cloning, reuses `Local<NameplateScratch>` collections, uses `Arc<str>` for `NameplateEntry::name`, and skips `flash_feed` rebuilds when simulation tick and target state are unchanged.

### BR-05 Bridge answer tracks call counts with String keys and clones the color table

| Field | Detail |
| --- | --- |
| Impact | Low (Very low complexity) |
| Location | [bridge.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/bridge.rs#L113-L147), [bridge.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/bridge.rs#L163-L166) |

`Bridge::answer` updates `self.calls` on every `ExternalInterface` call for diagnostics, and `getsGUIColorTable` clones the entire `Vec<String>` into `Vec<Value::String>` on every call. Remediation gates call counting behind `OPENHERO_FLASH_CALLS` or debug builds and caches the built `Value::List` for `getsGUIColorTable`.

---

## Optimization catalog for assets, SWFs, textures, and fonts

### AS-01 Duplicate archive Install opened on the flash hud thread

| Field | Detail |
| --- | --- |
| Impact | High (Low complexity) |
| Location | [thread.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/thread.rs#L304), [render.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/flash/render.rs#L376-L380) |

`render::start` opens a second full `tor_vfs::Install` (800,000 archive entries, ~60 to 80 MB of resident RAM) on the `flash hud` thread instead of reusing `viewer::SharedInstall` (`Arc<tor_vfs::Install>`). Remediation passes `SharedInstall` directly into `GameData` and `HudThread` and shares that same `Arc` with custom menu asset loaders.

### AS-02 swtor_fonts SWF decompressed and parsed multiple times and load_game_ui_font converts twice

| Field | Detail |
| --- | --- |
| Impact | High (Low to medium complexity) |
| Location | [lib.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/lib.rs#L2038-L2075), [render.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/flash/render.rs#L279-L307), [game/mod.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/game/mod.rs#L556-L564) |

`load_game_ui_font` converts `swtor_fonts.gfx` twice at startup (once for Regular and once for Bold), `font_library()` bypasses `swf_cache_path`, and `register_font_library` decompresses and parses all `DefineFont2` tags from scratch for every `Player` instance. Remediation extracts Regular and Bold TTFs in one pass, caches `swtor_fonts` in `swf_cache_path`, and stores parsed `DefineFont2` definitions in a shared `Arc<SwfFontCache>` reused by every `Player`.

### AS-03 install_hooks clones entire SWF and image buffers on every LOCAL_FILES and IMAGE_PROVIDER call

| Field | Detail |
| --- | --- |
| Impact | Medium (Low complexity) |
| Location | [lib.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/lib.rs#L2084-L2114) |

`LOCAL_FILES` clones multi-megabyte converted SWF byte vectors on every movie load, and `IMAGE_PROVIDER` clones full RGBA pixel buffers on every `img://` load. Remediation updates Ruffle's `LOCAL_FILES` and `HostImage` hook signatures in `third_party/ruffle` to accept `Arc<[u8]>` or `Arc<Vec<u8>>` for zero-copy sharing.

### AS-04 clear_startup_caches evicts shared pictures and movies before lazy panels load

| Field | Detail |
| --- | --- |
| Impact | Medium (Low complexity) |
| Location | [game/mod.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/game/mod.rs#L590-L599) |

`clear_startup_caches()` empties `self.pictures` and `self.movies` as soon as `Stage::Ready` is reached, forcing lazy panels (`bwaui_character_sheet`, `bwaui_inventory`, `bwaui_worldmap`) and custom menus to re-read and re-decode shared `bwa_uitexture_*.dds` atlases and library SWFs. Remediation keeps `pictures` and `movies` in a bounded LRU or `Weak<Picture>` cache instead of clearing them eagerly.

### AS-05 ImageCache keys by full address including dimensions and resizes synchronously on HUD thread

| Field | Detail |
| --- | --- |
| Impact | Medium (Low complexity) |
| Location | [game/mod.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/game/mod.rs#L126-L152), [game/mod.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/game/mod.rs#L620-L696), [images.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/game/images.rs#L102-L151) |

`ImageCache` keys entries by the raw `address` string (such as `img://gfx/icons/foo.dds:52,52` versus `:62,62`), decoding the same `.dds` file multiple times for different sizes and running float bilinear resizing synchronously on the HUD thread. Remediation caches decoded base-size `Arc<Image>` entries by normalized path separately from resized variants.

---

## Optimization catalog for input and hit-testing latency

### IN-01 Mouse move events are not coalesced and run mouse_hits_stage on every event

| Field | Detail |
| --- | --- |
| Impact | High (Very low complexity) |
| Location | [thread.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/thread.rs#L1146) |

Unlike `Command::Resize` and `Command::DynamicImage`, `Command::Mouse(Mouse::Move { .. })` is not coalesced during channel draining, so every queued move triggers full AVM1 rollover dispatch and a full `mouse_hits_stage()` tree walk. Remediation coalesces consecutive `Mouse::Move` events in the `try_recv()` loop so only the newest cursor position per batch reaches `hud.mouse` and `hud.mouse_hits_stage()`.

### IN-02 HudThread hits_stage blocks the main game thread up to 2 ms on every click

| Field | Detail |
| --- | --- |
| Impact | High (Low to medium complexity) |
| Location | [input.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/flash/input.rs#L362), [thread.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/thread.rs#L422-L430) |

Every mouse press calls `o.thread.hits_stage()`, blocking Bevy's main thread for up to 2 ms on `rx.recv_timeout`. When the HUD thread is mid-render, the call stalls for 2 ms and falls back to the stale `cursor_over()` value anyway. Remediation publishes a lock-free Z-ordered list of visible window bounding rectangles alongside each frame and uses `hits_stage()` only when the cursor falls inside a newly opened panel's bounds.

### IN-03 dragger_carries and finish_swtor_outfit_drop run on every left click and release

| Field | Detail |
| --- | --- |
| Impact | Medium (Low complexity) |
| Location | [lib.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/lib.rs#L1387-L1389), [lib.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/lib.rs#L1443-L1457) |

`mouse_now` queries `as.Dragger.m_isDragging` through AVM1 on every left press, and `mouse_event` calls `finish_swtor_outfit_drop(ctx)` on every left release even when no drag is active and Outfitter is closed. Remediation tracks active drag state in `Bridge` (set on `cmdDragIconBegin`, cleared on `cmdDragIconEnd`, `cmdDragIconClear`, and `handleDroppedOntoSelf`) and gates both calls on that flag.

---

## Custom menu injection scaling architecture

Loading custom menus alongside the game's 42+ interface movies multiplies GPU, VRAM, font, CPU, and input costs if each menu spawns its own `Player`. The table below contrasts naive per-menu hosting against the shared-host architecture adopted in [FLASH-MENU-INJECTION-FRAMEWORK.md](file:///run/media/system/HD2/working%20files/OpenHero/docs/FLASH-MENU-INJECTION-FRAMEWORK.md).

| Resource | Naive per-menu Player hosting (N menus) | Shared-host architecture |
| --- | --- | --- |
| GPU and VRAM | N `Descriptors`, 2N ping-pong blitter textures, and N full-window 4x MSAA targets (up to 132 MB per 4K menu). | One primary `Player` (or shared `Arc<Descriptors>` with tight-rect `TextureTarget`s sized to the menu's actual bounds). |
| Compositing | N full-screen alpha-blended `PremultipliedHudMaterial` quads overdrawing 100% of screen pixels. | One HUD composite pass for child `MovieClip`s on `ui_hud`'s stage, or tight-rect UI nodes for isolated AVM2 menus. |
| Fonts | N `swtor_fonts.gfx` decompressions, N `DefineFont2` parses, and N separate glyph atlases. | One shared `Arc<SwfFontCache>` and one glyph atlas inside the primary `Player`. |
| CPU and AVM ticks | N threads or sequential `tick()` calls and N full-stage `fix_stretched_edit_texts` walks. | Visibility-gated ticking where hidden menus perform zero `tick()` and zero `render()` work, paired with event-driven state diffs. |
| Input and hit-testing | N `mouse_hits_stage()` tree walks on every `Mouse::Move`. | Coalesced `Mouse::Move` events plus Z-ordered bounding-box early-out so only the topmost hit menu processes input. |

### Day-one scaling requirements

1. Host custom menus as child `MovieClip`s on `ui_hud`'s primary `Player` by default, reserving tight-rect secondary `Player`s with shared `Arc<Descriptors>` strictly for AVM2 mod SWFs.
2. Pause ticking, `enterFrame` callbacks, and bridge sync completely whenever a custom menu is hidden.
3. Push state changes through dirty-flag `MenuPatch` diffs and `O(1)` handler dispatch instead of per-frame `ExternalInterface` polling.
4. Coalesce `Mouse::Move` events and pre-filter hits against a Z-ordered bounding-box table before touching Ruffle.
5. Exclude custom menus from `fix_stretched_edit_texts` and set `cacheAsBitmap = true` on static window chrome containers.
6. Share `Arc<tor_vfs::Install>`, `Arc<SwfFontCache>`, and bounded `GameData` texture caches across every movie host.

---

## Prioritized remediation and optimization roadmap

| Priority tier | Target work items | Outcome |
| --- | --- | --- |
| Tier 1 (Menu injection blockers) | `FA-01`, `FA-02`, `FA-05`, `FA-10`, `FA-14`, `FA-15`, `FA-17`, `FA-24`, `FA-25`, `FA-30`, `FA-32`, `FA-33`, `FA-35`, `FA-36`, `FA-41`, `FA-43`, `FA-44` | Unblocks Phase 1 and Phase 2 of the custom menu injection framework with safe asset loading, AVM1 marshaling, dynamic registries, full keyboard input, and clean hit-testing. |
| Tier 2 (High-impact latency and memory wins) | `RP-01`, `RP-02`, `RP-03`, `RP-04`, `AV-01`, `AV-02`, `BR-01`, `BR-02`, `AS-01`, `AS-02`, `IN-01`, `IN-02` | Removes main-thread blocking stalls, cuts 60 to 80 MB of duplicate VFS RAM, eliminates 4x MSAA full-stage redraw waste, and removes per-tick AVM1 and mutex/clone overhead. |
| Tier 3 (Reliability and robustness hardening) | `FA-03`, `FA-06`, `FA-07`, `FA-08`, `FA-09`, `FA-11`, `FA-12`, `FA-16`, `FA-18`, `FA-19`, `FA-23`, `FA-26`, `FA-27`, `FA-28`, `FA-34`, `FA-42`, `FA-45` | Eliminates RTT memory leaks, channel deadlocks, mutex poison swallowing, resize races, and `RefCell` re-entrancy panics. |
| Tier 4 (Medium and low polish and extensibility) | `FA-13`, `FA-20`, `FA-21`, `FA-22`, `FA-29`, `FA-31`, `FA-37`, `FA-38`, `FA-39`, `FA-40`, `RP-05`, `RP-06`, `RP-07`, `RP-08`, `AV-03`, `AV-04`, `AV-05`, `AV-06`, `BR-03`, `BR-04`, `BR-05`, `AS-03`, `AS-04`, `AS-05`, `IN-03` | Adds dynamic `PreferencesWindow` pages, typed coordinate wrappers, parallelized `FlashSet`, minimap rotation fast-path, and optimized secondary movie hosts and asset caches. |
