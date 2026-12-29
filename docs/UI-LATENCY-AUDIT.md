---
schema_version: 1
document_type: ui_latency_audit
repository: .
branch: main
commit: 1fc9467
audit_date: "2026-12-09"
scope: "SWTOR Flash HUD and the Bevy UI around it: input dispatch, HUD cadence, per-frame sync, GPU handoff, panel open path"
---

# OpenHero UI responsiveness audit

> This is a record of 9 December 2026, not the current state. Source paths were updated after the crates were split, and line numbers are from the audit date. For the current interface, see [DOCKED-BEVY-PANELS.md](DOCKED-BEVY-PANELS.md) and [FLASH-MENU-INJECTION-REFERENCE.md](FLASH-MENU-INJECTION-REFERENCE.md).

This document audits how long it takes a press of a mouse button or a key to show up on screen in OpenHero's interface, and what the HUD costs per frame on both threads. It compares each stage against what `swtor.exe` does, and lists every finding with its location, its cause, and the change that removes it.

The audit is static. No profiler was run against a live viewer, so every cost below is either measured from the shipped movie files, taken from an existing measurement in `memory/openhero-flash-hud.md`, or counted from the code. Where a number is an estimate it says so.

## 0. Progress on this branch

Branch `feat/ui-latency`, in the `OpenHero-ui-latency` worktree, implements the first group of fixes.

| Finding | State |
| :--- | :--- |
| `UI-01` | Landed. The game asks for a frame each frame it shows (`HudThread::request_frame`), and `swap_hud_gpu_texture` takes a frame the HUD finished drawing after `show` ran, in `Prepare`, so it reaches the frame being drawn instead of the next one. No blocking wait was added. |
| `UI-02` | Landed. A discrete mouse or key event draws at once instead of waiting for the 16 ms gate. |
| `UI-03` | Landed. Panel open and close events wait in `Overlay::pending_panel_events` and are sent by `sync_panels` after the replay, in the same command batch the HUD drains before it ticks. The 80 ms and 350 ms pulses still run, because a panel whose movie is still loading needs them. |
| `UI-05` | Landed. The dock is read when something opens, closes, moves or resizes, plus every 150 ms, and a drawn frame carries that snapshot instead of a fresh stage walk. |
| `UI-06` | Landed as a throttle, not a removal. The repair runs on every fourth draw, because a panel's content movie can finish loading well after the four-tick window in `advance()`; a later fix exists for exactly that case. |
| `UI-10` | Landed. The Bevy HUD model is not built while SWTOR's HUD covers the window and no menu, picker, creator, conversation or defeat panel is up. The reticle is still updated. |
| `UI-11` | Landed. `send` reads the last feed where it stands and writes the new one into it field by field, so the strings and vectors it already holds are kept. The two full copies of the feed per changed frame are gone, and a frame where only health moved allocates nothing. |
| `UI-13` | Landed. The plate list is rewritten in place and sent only when something on screen changed. Screen positions are quantized to whole pixels, health to whole percent and distance to 5 cm, and the name buffer and one shared name string are reused. An unchanged list no longer reaches the movie, so it no longer writes every property and draws itself again. |
| `UI-14` | Landed as a redraw limit, not as a GPU crop. The minimap is redrawn when the player has moved one of its texels or turned by a degree, rather than 5 cm or half a degree, and vertical movement no longer counts as movement. |
| `UI-07` | Landed. The thread waits for the movie's next frame, with 33 ms as the floor, so it ticks about 30 times a second instead of 62.5. A discrete event still ticks at once, a mouse move does not, and the host's draw requests only draw. The ActionScript frame count is unchanged, because Ruffle already paced it against the header rate. |
| `UI-09` | Landed. The panel-window reveal and stretched-text repairs run for 64 ms after a panel opens or the window resizes, instead of for four ticks, so the window keeps its length at the slower cadence. |
| `UI-08` | Landed. The thread waits for the movie's next frame in every stage, so a loading or settling movie no longer loops with no sleep. The settling counter now counts five frames rather than twenty ticks, so the HUD still comes up at the same point in start-up. |
| `UI-04` | Landed as a fresh pick rather than a reordering. When a button goes down the host asks the movie whether the cursor is over something it draws, and waits at most 2 ms for the answer, falling back to the cached one. That answer decides both whether the press is sent and whether the world gets the click. |
| `UI-16` | Landed in part. The HUD frame is blitted straight into Bevy's own image with a second pipeline whose target is sRGB, so the full-window copy in `Prepare` is gone. The nameplate frame is still copied, and the bind group, source view and command encoder are still built for every blit. The two ping-pong textures remain for the frames drawn before the render world publishes the image. |
| `UI-12` | Landed as caching, not as a fingerprint. The quickbar's abilities and an effect's name, tooltip and icon are formatted once and shared by reference count, so a feed built every frame copies pointers and numbers. A fingerprint was rejected because a field left out of it would leave the HUD stale until something else moved. |
| `UI-17` | Landed. On the shared GPU path the two full-window images are render-world only, so their 33 MB pixel buffers are dropped after upload. At 4K that releases 66 MB. The CPU-readback path keeps its pixels, because it reads them. |
| `UI-18` | Landed. The active flag is an atomic, so the dock, cursor and show systems read it without the bridge lock. `show` takes one lock for both waiting frames instead of one each, and the render world's promote takes one lock for the ids, the draw target, both slots and both frames. |
| `UI-19` | Landed in part. Each of the four panels is opened for one settling frame and closed on the next, while nothing is drawn, so the window and its content movie load before the player asks. The wait from an open to its content, and from an open to its first drawn frame, is now logged. |
| `UI-20` | Landed. The starter gear icons are resolved once and kept, so a loadout change no longer reads and parses item records again, and the inventory seeds as soon as the install and catalog can answer instead of on the first frame that the player unit exists. |
| `UI-21` | Landed. The close report from a window is matched against a table that names every toggle the host opens a window with, including preferences, the world map and the layout editor, and a window name that matches nothing is logged. |
| `UI-22` | Landed. The panel reveal and the stretched-text repair run for four seconds after a panel is asked for, sweeping once every fourth HUD tick, instead of 64 ms, and the fixup extends itself whenever a window fills. |
| `UI-23` | Landed. Item, ability, effect and currency icons are handed to one background thread when they are pushed, which reads and decodes them, so the HUD thread only resizes a finished picture. The queue and the cache are capped at 512 entries each, and an address that was not prefetched still takes the old synchronous path. |

The input-to-pixels time is now measured rather than derived. `HudThread::note_input` records when a click, key or wheel turn is sent, the HUD thread times the frame drawn in answer to it, and every frame carries its own `drawn_at` so the host can report how old it was when it took it. The 15 second log line reports both numbers.

Verification on this branch: the release build compiles with no warnings, and the first commit was run on screen and confirmed working. The three per-frame cuts (`UI-11`, `UI-13`, `UI-14`), the slower tick (`UI-07`, with `UI-09`), the loading wait (`UI-08`), the press pick (`UI-04`), the straight-to-image blit (`UI-16`), the shared ability text (`UI-12`), the released image buffers (`UI-17`), the single-lock bridge (`UI-18`) and the settle-time panel warm-up (`UI-19`) have only been compiled.

The panel warm-up did run in the compiled build: the log shows a window taking its content 592 to 870 ms after the settle-time open, which is time the player never waits for. The longer fixup (`UI-22`) was seen working in the same build, which logged `SWTOR HUD filled the abilities window 631 ms after it was asked for`; the old 64 ms window closed before that point, so the close button and the text repairs never reached it. The icon cache and early seeding (`UI-20`), and the close table (`UI-21`), have only been compiled. The prefetch worker (`UI-23`) was seen decoding icon files in a run with `OPENHERO_IMG_DEBUG=1`, where `gfx/icons/sweep.dds` came back as 2832 bytes, and two runs either side of the change drew a frame in the same 6 to 26 ms range, so no change in draw cost is attributed to it. The addresses it cannot fetch are the item icons: the starter gear's icon fields are `ipp.*` spec names rather than file paths, so a gear slot's picture still comes from the synchronous path or not at all. Whether the HUD shows those slots without an icon has not been checked. What the first real open costs afterwards is not yet measured, because the control socket refused every connection in those runs. The loading wait was timed from the log at start-up: the first HUD frame comes 1.92 s after launch and the area finishes drawing at 7.35 s. The press pick has not been clicked against a window that just opened. The blit's direct path is confirmed by its log line and the absence of GPU validation errors, but its colours have not been compared on screen against the copy path. No profiler run has been made, so their size in milliseconds is still unmeasured, and the nameplate, minimap, panel-open and animation behaviour all need a check on screen.

## 1. The two measurements this audit rests on

**Movie frame rates.** SWTOR's movies carry their own frame rate in the movie header. `crates/flash_hud/src/convert.rs` copies the header through unchanged (`let mut out = body[..header_end].to_vec();`), so the converted files in `~/.cache/openhero/swf-v1/` still carry the authored value. Reading the header of each movie gives:

| Movie | Frame rate |
| :--- | ---: |
| `ui_hud` | 30 fps |
| `bwaui_panel_window` | 24 fps |
| `bwaui_panel_small_window` | 24 fps |
| `bwaui_menubar` | 24 fps |
| `bwaui_nameplate_component` | 24 fps |
| `bwaui_bars` | 24 fps |
| `bwaui_hud_worldmap` | 24 fps |

The HUD therefore re-runs its timeline 30 times a second in SWTOR, and the panel movies 24 times a second. OpenHero advances at `FRAME_INTERVAL = 16 ms`, which is 62.5 times a second (`crates/flash_hud/src/thread.rs:100`). Ruffle already paces `run_frame()` against the movie's own rate, so the extra ticks do not run more ActionScript frames, but they do run the HUD's own per-tick harness twice as often as SWTOR runs its whole HUD pass.

**What is already measured.** From `memory/openhero-flash-hud.md`, and logged every 15 seconds by `render.rs::show`: an ActionScript step costs 4.4 to 5.4 ms and a drawn frame costs 6.0 to 12.0 ms, after the `StageQuality::Low` and cached-movie work. Opening `CharacterSheet` in the compiled trace took 238.2 ms across 2 ticks.

## 2. How SWTOR orders the work, and how OpenHero orders it

**SWTOR.** `SF_GFx_GUIControl` (primary vtable `0x1414c9a90`) inherits from HeroEngine's `GUIControl`, and its overrides at `0x1407e3500` (mouse move), `0x1407e3890` (mouse down), `0x1407e3c50` (key down) and `0x1407e3e50` (character input) forward the event into the hosted movie. Only drawing is moved off the game thread: `Scaleform::BWA::SF_GFx_RenderManager` is a `Scaleform::Thread` fed by `Scaleform::BWA::RTCommandQueue`.

**OpenHero.** The whole movie, input and drawing alike, lives on the `flash hud` thread. The game sends input over an `mpsc` channel and takes finished frames back through a `Mutex` slot.

Ruffle dispatches input synchronously inside `Player::handle_event` (`third_party/ruffle/core/src/player.rs:1083` and `1130`), so OpenHero's ActionScript handler runs within microseconds of the channel hop, the same as SWTOR's. The difference is entirely in what happens after the handler runs: OpenHero must wait for a render gate, then for a second copy pass, then for the next game frame.

*Inference.* The binary notes record the input entry points and the render thread separately but do not name the frame the movie is advanced on. Reading them together with the `RTCommandQueue` design, I infer that SWTOR advances the movie on the game or UI thread and hands completed draw commands to the render thread, so input handled this frame is drawn this frame. This is an inference and it is the one thing in this document I could not read off the bytes directly.

## 3. The click-to-pixels chain, stage by stage

| Stage | Where | Cost now | SWTOR |
| :--- | :--- | :--- | :--- |
| OS event to `pointer()` | `flash/input.rs::pointer`, `PreUpdate` after `InputSystems` | 0 to 16.7 ms (up to one game frame) | Handled on the input pass, same frame |
| Channel hop and dispatch | `thread.rs` loop, `FlashHud::mouse` | Under 1 ms, wakes on `recv_timeout` | Direct call |
| ActionScript handler | `Player::handle_event` | Synchronous, inside the hop | Synchronous |
| Wait for a draw | `thread.rs`, `render_due` gate | **0 to 16 ms**, and nothing forces a draw on input | Same frame |
| Ruffle draw and blit | `FlashHud::render_to_gpu`, `GpuBlitter::blit` | 6 to 12 ms plus a full-window pass | Render thread, queued this frame |
| Handoff to Bevy | `render.rs::show` then `swap_hud_gpu_texture` in `RenderSystems::Prepare` | **One extra game frame** if the frame was produced after `show()` | Not applicable |
| Present | Bevy | Same frame | Same frame |

A press therefore lands on screen between 17 and 50 ms later, and typically nearer 40 ms. The two avoidable parts are the draw gate and the handoff frame.

## 4. Findings

Each finding gives the location, the cause, the cost and the fix. They are ordered by how much they affect what a player feels.

### Input to pixels

**`UI-01` The HUD draws on its own clock, not the game's.**
`crates/flash_hud/src/thread.rs:792` decides to draw only when `last_frame.elapsed() >= FRAME_INTERVAL`, and `crates/openhero/src/flash/render.rs::show` takes whatever happens to be in the slot during `Update`. A frame produced a microsecond after `show` has run waits for the next game frame, which adds a whole 16.7 ms at 60 Hz. **Fix:** give `HudThread` a frame handshake. `show()` asks for a draw and waits up to a few milliseconds for a frame number newer than the one it last took, then copies it in `Prepare` of the same frame. **Expected:** removes the handoff frame, taking typical latency from about 40 ms to about 25 ms.

**`UI-02` A discrete input event forces a step but not a draw.**
The comment above the tick gate (`thread.rs:718`) says the HUD runs "immediately when a discrete event arrives", but `discrete_event` only bypasses the 16 ms tick gate. The draw below it still waits for `last_frame.elapsed() >= FRAME_INTERVAL`. **Fix:** when `discrete_event` is true, draw immediately and reset `last_frame`. **Expected:** removes up to 16 ms from every click, keypress and wheel turn. This is a one-line change and it is the cheapest win in the document.

**`UI-03` A panel opens before its data is ready.**
`Overlay::schedule_panel_sync` (`flash/mod.rs:295`) sets the replay 80 ms later with a second pass at 350 ms. The open event reaches the movie in the same frame the key was pressed, so the window appears empty and fills a fifth of a second later. SWTOR's windows are filled from data that is already resident. **Fix:** push panel data before invoking the open event, and use the 80 ms pass only for panels whose SWF is still loading. Keep the 350 ms follow-up. **Expected:** a window that is complete on its first drawn frame.

**`UI-04` The press test reads the previous frame.**
`flash/input.rs::pointer` decides whether a press belongs to the HUD from `overlay.thread.cursor_over()`, and in the CPU-readback path from the alpha channel of the image presented last frame. After a window opens, the first click can therefore fall through to the world. **Fix:** send the press and let Ruffle's own pick decide, reading `Player::mouse_hits_stage` after the event. Ruffle already hit-tests inside `handle_event`, so the answer costs nothing extra. **Expected:** the first click after any open or close always lands on the window it aims at.

### Work the HUD thread does that it does not need to

**`UI-05` `prefs_dock_state()` runs after every drawn frame.**
`thread.rs:801` calls it inside the draw block, and `thread.rs:764` calls it again on a 150 ms poll. Each call allocates an activation and about ten `AvmString`s, reads `as.UI.Window.PreferencesWindow.PreferencesWindow`, falls back to `getWindowManager().getWindow("PreferencesWindow")`, calls `isVisible()`, and scans the stage render list for the character sheet (`third_party/ruffle/core/src/external.rs:676` and `743`). None of that can change between frames unless something opened, closed, moved or resized a window. **Fix:** poll on the events that can change it (F10, a panel open or close, a profile load, a resize, a window drag) plus the existing 150 ms fallback, and drop the call from the draw path. **Expected:** removes one to three ActionScript calls and a stage scan from every drawn frame.

**`UI-06` `fix_stretched_edit_texts()` walks the whole tree on every draw.**
`crates/flash_hud/src/lib.rs:1333` and `1351` call it immediately before `player.render()` on both the GPU and the readback path. `advance()` already runs it for four ticks after a panel window appears (`lib.rs:525`), which is the case it exists for. **Fix:** drop the two per-draw calls and keep the gated one, adding a call after `resize`. **Expected:** one full display-tree walk removed per drawn frame.

**`UI-07` The HUD is ticked 62.5 times a second for a 30 fps movie.**
`FRAME_INTERVAL` is 16 ms and `FlashHud::time_til_next_frame()` (`lib.rs:1299`) is exposed but never called by the host, even though Ruffle's `TickMode::Scheduling` exists for exactly this. Each tick runs `executor.run()` twice, `Player::tick`, then `advance()`, which can create up to three more update contexts (pending variables, the custom-functions bind, and the profile and dialog replays). **Fix:** schedule the next tick from `time_til_next_frame()`, clamped to a 30 Hz ceiling, and use the movie's own rate for the nameplate movie. Keep the immediate wake on commands. **Expected:** halves the harness cost of the HUD thread. The ActionScript frame count is unchanged either way, because Ruffle already paces `run_frame` against the header rate; what halves is the per-tick work around it.

**`UI-08` Loading spins at full speed.**
The `recv_timeout` wait at the bottom of the loop is skipped unless `stage() == Ready`, so during `Loading` and `Settling` the thread ticks with no sleep, competing for a core with the area loaders and the catalog build. **Fix:** sleep to the movie's frame interval in every stage.

**`UI-09` `panel_fixup_ticks = 4` is written in ticks, not milliseconds.**
`lib.rs:513` waits four ticks before binding `window.panelGroup`, `btnClose` and the drag area, which is 64 ms today. Changing the cadence in `UI-07` would make the same code wait 133 ms. **Fix:** convert the counter to a deadline so it stays constant when the cadence changes.

### Per-frame work on the game thread

**`UI-10` The Bevy fallback HUD is fully built while it is hidden.**
`hud_bridge::hud` runs every frame in `Stage::Hud` and calls `flash_feed` plus `build_hud` (`main.rs:559`). `build_hud` formats the health text, the resource text, the buff line, the threat list, 11 slot models with key labels and names, the combat log tail, four status lines and the help text, which is 60 or more allocations per frame. Every one of those parts is then hidden because `model.hide_combat = g.flash_hud`. **Fix:** skip `build_hud` and `hud::apply` entirely while the SWTOR HUD is up and shown, keeping only the feed. **Expected:** 60 or more allocations per frame removed from the game thread during normal play.

**`UI-11` The sent feed is deep-cloned on every change.**
`flash/sync.rs::send` ends with `overlay.sent = feed.clone()`. `Feed` holds two or three `Unit`s with `String` names and classes, a `Vec<EffectSlot>` whose entries carry three `String`s each, and 24 `Slot`s each holding a full `flash_hud::game::Ability` with an icon, a name, a formatted description and a damage type. In combat the health changes every frame, so the whole structure is cloned every frame. **Fix:** compare field by field against `overlay.sent` without cloning, or store the sent abilities behind `Arc` so the clone is a refcount bump. **Expected:** the largest remaining per-frame allocation site on the game thread removed.

**`UI-12` The feed is rebuilt from formatted strings every frame.**
`hud_bridge::flash_feed` formats unit names, class lines, effect names and descriptions, and chat lines on every frame, and the result is compared with `*feed != next` afterwards. **Fix:** compute a cheap fingerprint first, the way `panels_sync` already does for missions and the character sheet, and only format when it changes. Intern the names with `Arc<str>`.

**`UI-13` Nameplates are rebuilt and sent every frame.**
`flash/sync.rs::sync_nameplates` allocates two `String`s per unit, builds a fresh `Vec<NameplateEntry>` and sends it over the channel every frame, and the HUD thread then writes every property on every entry. Positions move less than a pixel per frame and health moves in buckets. **Fix:** quantize screen position to whole pixels and health to percent, compare against the last sent list, and send only on change. Reuse the vector.

**`UI-14` The minimap is re-rendered per pixel on every step and turn.**
`flash/maps.rs::render_minimap` loops 256 by 256 texels with a bilinear sample each (`sample_bilinear`), allocates 262,144 bytes, and runs whenever the player has moved 5 cm or turned half a degree (`panels_sync.rs`, the `redraw` test), which is most frames while walking. The result then crosses the channel as a fresh `Image` and is uploaded as a texture. **Fix:** quantize movement to one minimap texel and facing to the arrow's own granularity, reuse a scratch buffer, and render the minimap once per HUD frame rather than once per game frame. A GPU version of the same crop is the longer-term answer.

**`UI-15` Eleven systems are chained in one set.**
`flash/mod.rs:356` chains `resize`, `send`, `sync_panels`, `sync_nameplates`, `update_portraits`, `show`, the three dock systems, `hide_own_combat_panels` and `step_aside`. Only `show` genuinely has to run last, and only the dock systems depend on each other. **Fix:** unchain `send`, `sync_panels`, `sync_nameplates` and the docks, and order `show` with `.before(...)` on the systems that feed it.

### GPU transport

**`UI-16` Every frame is copied twice across the whole window.**
`GpuBlitter::blit` draws a fullscreen triangle into one of two ping-pong textures, and then `swap_hud_gpu_texture` copies that texture into Bevy's `Image` with `copy_texture_to_texture`. At 3840 by 2160 that is 33.2 MB written twice per drawn frame, which is about 4.1 GB/s of VRAM traffic at 62.5 draws a second, plus a new `TextureView`, `BindGroup` and `CommandEncoder` allocated per blit (`gpu_blit.rs`, `blit`). **Fix:** render Ruffle straight into the Bevy `Image` texture with the un-premultiply folded into the presentation, either as a small `UiMaterial` that samples Ruffle's own texture, or by writing straight alpha in the blit target that Bevy then samples. Either way one copy disappears and the ping-pong pair becomes unnecessary. Cache the bind group per texture instead of building it per frame.

**`UI-17` The HUD images keep a CPU copy they never read.**
`render::blank` builds the overlay images with `RenderAssetUsages::default()`, which is `MAIN_WORLD | RENDER_WORLD`. In the shared-GPU path the pixel data in the main world is never read, and at 4K each of the two images holds 33 MB that never changes, plus a full-window zeroing on every resize. **Fix:** use `RENDER_WORLD` for both images when the shared GPU path is active. **Expected:** 66 MB of resident RAM released at 4K.

**`UI-18` The bridge mutex is taken several times per frame.**
`show` and `swap_hud_gpu_texture` lock the same `Mutex` for the image id, the pending frame, and the size check, and the dock systems lock it again to read `active`. **Fix:** keep the image ids and the active flag in atomics, and leave only the frame slot behind the mutex.

### Panel open path

**`UI-19` Opening a panel costs about a quarter of a second.**
The compiled trace measures 238.2 ms from the open event to a valid `window.content`. Part of that is the panel SWF being instantiated and its content movie loaded, and part is the four-tick fixup. SWTOR opens these windows from a resident movie and shows content immediately. **Fix:** pre-instantiate the four main panels (`bwaui_panel_window` and `bwaui_panel_small_window`) during `Settling` rather than on first open, and apply `UI-01` and `UI-02` so the first drawn frame after the press already contains the window. **Expected:** the empty-frame gap before a window appears goes from about 250 ms to one frame.

## 5. What is already right, and should not be touched

- Input reaches the movie synchronously. The channel hop is a wakeup, not a queue drain, and `handle_event` dispatches inside the same call.
- Ruffle's `needs_render()` gates drawing, so drawn frames already run at about the movie's rate rather than at the tick rate.
- `StageQuality::Low` and the converted-movie RAM cache are in place, and the measured step and draw costs above are the result.
- The quickbar diff in `send_bar` only sends slots that changed, and cooldowns and effects are diffed, so the old "clear all 72 slots" behaviour is gone.
- `options_fingerprint`, the mission hash, the character sheet key and the map note hash all avoid their expensive rebuilds correctly.
- Movies are not shared by URL in Ruffle's `Library`, which is what keeps multi-frame symbols working.

## 6. Recommended order

| Step | Findings | Risk | Why first |
| :--- | :--- | :--- | :--- |
| 1 | `UI-02`, `UI-05`, `UI-06` | Very low | Three local changes that remove up to 16 ms from every input and two stage walks from every draw |
| 2 | `UI-10`, `UI-13`, `UI-14` | Low | Removes the largest allocation and CPU loops from the game thread without touching the HUD runtime |
| 3 | `UI-01`, `UI-03` | Medium | Removes the handoff frame and the empty-window gap, which is what a player notices most |
| 4 | `UI-07`, `UI-08`, `UI-09` | Medium | Halves the HUD thread's harness cost, and needs the tick deadline change to stay visible-behaviour neutral |
| 5 | `UI-11`, `UI-12` | Medium | Removes the remaining per-frame clones and formatting |
| 6 | `UI-16`, `UI-17`, `UI-18` | Medium | Removes a full-window GPU copy and 66 MB of RAM at 4K |
| 7 | `UI-04`, `UI-15`, `UI-19` | Medium | Correctness of the first click, schedule parallelism, and instant panels |

## 7. What was audited

Every file below was read in full or across the cited ranges.

- `crates/flash_hud/src/thread.rs` (all 904 lines): the thread loop, command dispatch, tick gate, draw gate, dock polling, nameplate movie, status reporting.
- `crates/flash_hud/src/lib.rs`: `FlashHud` construction, `tick`, `advance`, `apply_profile`, `apply_dialog`, `prefs_dock_state`, `inspect_ui`, `objects_at`, `mouse`, `key`, `invoke`, `call`, `resize`, `render_to_gpu`, `render_into`, `render`, `register_font_library`.
- `crates/flash_hud/src/gpu_blit.rs` (all): `SharedGpu`, `GpuFrame`, `OutputSlot`, the un-premultiply shader, `GpuBlitter::blit`.
- `crates/flash_hud/src/convert.rs`: the header copy that preserves the authored frame rate, and the tag swap.
- `crates/flash_hud/src/backends.rs`: the clipboard path.
- `crates/openhero/src/flash/mod.rs` (all): the `Overlay` resource, `schedule_panel_sync`, the plugin's system sets, `finish` and the shared GPU handoff.
- `crates/openhero/src/flash/render.rs` (all): `start`, `blank`, `resize`, `show`, `prime`, `swap_hud_gpu_texture`, `change_root`.
- `crates/openhero/src/flash/input.rs` (all): `pointer`, `forward_keyboard`, hotkeys, dock hit tests, the cursor path.
- `crates/openhero/src/flash/sync.rs` (all): `send`, `send_bar`, `send_unit`, `send_effects`, `sync_nameplates`.
- `crates/openhero/src/flash/panels_sync.rs`: `options_fingerprint`, `build_options`, `sync_panels`, the mission and map gates, the minimap redraw test.
- `crates/openhero/src/flash/docks.rs` (all): `hide_own_combat_panels`, `menubar_dock`, `issue_dock`, `step_aside`.
- `crates/openhero/src/flash/maps.rs`: `render_minimap`, `render_radar`, `render_area_worldmap`, `sample_bilinear`, `page_pixels`.
- `crates/openhero/src/hud_bridge.rs`: `flash_feed`, `build_hud`, `hud`, `cursor`, the ability metadata cache.
- `third_party/ruffle/core/src/player.rs`: `tick`, `TickMode`, `time_til_next_frame`, `needs_render`, `handle_event`, `handle_input_event`, `mouse_hits_stage`.
- `third_party/ruffle/core/src/external.rs`: `prefs_dock_state`, `find_character_sheet_rect`, `find_prefs_window`, `fix_stretched_edit_texts`.
- `swtor-binary-notes/SCALEFORM-EXE-REFERENCE.md` and `swtor-binary-notes/LEGACY-UI-INPUT-NAV-BINARY-REFERENCE.md`: the input entry points, the render thread, and the native MapContainer and nameplate paths.
- The movie headers of `ui_hud`, `bwaui_panel_window`, `bwaui_panel_small_window`, `bwaui_menubar`, `bwaui_nameplate_component`, `bwaui_bars` and `bwaui_hud_worldmap` in `~/.cache/openhero/swf-v1/`.

## 8. Coverage gaps

- No profiler or trace was run against a live viewer. The split of the 4.4 to 5.4 ms step between Ruffle's `run_frame` and `FlashHud::advance` is unmeasured, so `UI-07`'s expected gain is an inference from the code path, not a measurement.
- The latency figures in section 3 are derived from the schedule in the code, not from a click-to-photon capture. A capture needs the shared-GPU path running with a frame counter logged on both sides.
- SWTOR's advance call site was not disassembled. The ordering claim in section 2 is an inference.
- Whether SWTOR redraws its HUD on every frame or only when dirty was not established.
- The correctness of the `ui_hud` timeline against 30 fps was not re-checked after the `StageQuality::Low` change; only the cost was measured.
- The front end (character select, character creator) runs the same runtime and inherits every finding, but its own startup path was not audited.
- `crates/viewer_hud`'s fallback `apply()` styling was not audited beyond the `hide_combat` flag in `hud_bridge`.
- Conversation HUD timing, flytext timing and the docked Bevy panels' layout cost were not measured.
