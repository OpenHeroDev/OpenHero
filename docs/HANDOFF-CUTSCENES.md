# Cutscene audit handoff

> **This is a record, not the current state.** It describes 2 December 2026. Source paths were updated after the crates were split, and line numbers are from that date. [`CUTSCENE-SPEC.md`](CUTSCENE-SPEC.md) describes how conversations and cutscenes work now.

This note records where the cutscene audit work stood on 2 December 2026 after the `cutscene-audit-fixes` branch was prepared. It lists the fixes completed in code and the remaining items that require reading a live Star Wars The Old Republic install or adding renderer and audio systems.

## Completed on `cutscene-audit-fixes`

### Track conditions and keyframe parsing

- `Timeline::matches` in `crates/fmt_swtor/src/cnv.rs` now evaluates `Is Faction` (`"republic"` or `"empire"`) from the player's base class.
- `Timeline::matches` now evaluates `Is Weapon Type` (`"melee"` or `"ranged"`) from the player's base class, and `Timeline::matches_with_weapon` accepts an explicit weapon override.
- `camera_values` in `crates/fmt_swtor/src/cnv.rs` now uses `looks_like_camera_mark_name`, which requires a `CAM` or `AUTO` prefix so posture, hyperspace, and shake strings do not match as camera marks.
- `parse_timelines` in `crates/fmt_swtor/src/cnv.rs` clamps negative keyframe timestamps to `0.0` seconds.

### Camera pans, overrides, and targets

- `Director` in `crates/swtor_story/src/cutscene.rs` now interpolates camera position, rotation, and field of view on separate channels using `move`, `rotate`, `fovchange`, `cameramoveduration`, `camerarotateduration`, `camerafovduration`, `movetype`, `rotatetype`, and `fovtype` (`Linear`, `EaseIn`, `EaseOut`, and `EaseInOut`).
- `Director` now applies `overrideFOV` and `overrideRotationX`, `overrideRotationY`, and `overrideRotationZ` offsets to camera shots.
- `crates/fmt_swtor/src/cnv.rs` now defines `ACTOR_CC_1` through `ACTOR_CC_4` from the 64-bit FNV-1a hashes of `"CC 1"` through `"CC 4"`, and `Director` resolves them to `ActorTarget::Companion`.
- `Set Look At` and `Set Target` both use `Director::resolve_look_at` and accept `CC 1` through `CC 4` as well as `COMPANION 1` through `COMPANION 4`.

### Flags, fades, and new timeline events

- `Hide Actor` now reads `action.flag` when `action.arg` is neither `"true"` nor `"false"`.
- `Fade to Black` and `Fade from Black` now parse `IN` and `OUT` as `0.5` seconds and advance `FadeState` by any `start` parameter.
- `Director` now emits `CutsceneEvent::CameraShake` for `Play Camera Shake` and `CutsceneEvent::HologramMode` for `Change Hologram Mode`, and `crates/viewer_talk/src/lib.rs` logs both events.
- `crates/swtor_story/examples/cnv_audit.rs` now includes `Set Target`, `Play Camera Shake`, `Change Hologram Mode`, `Is Faction`, `Is Weapon Type`, and `ACTOR_CC_1` through `ACTOR_CC_4` in its tracked sets.

## Remaining work

### Audit checks requiring a live install

These items could not be settled without reading the live Star Wars The Old Republic files with `OPENHERO_GAME_DIR=<install> cargo run -p swtor_world --release --example cnv_audit`.

1. Re-run `cnv_audit` to measure the updated unhandled action and slot counts after the changes above.
2. Identify the remaining 241 unnamed actor slot hashes by inspecting the conversations and actions where `cnv_audit` reports them, then add their FNV-1a constants to `crates/fmt_swtor/src/cnv.rs` and `Director::resolve_target`.
3. Map the second set of class predicate references (`0x0f74c2d68f490065` through `0x0f74c2d68f490070`) in `parse_classes` by pairing them against live nodes in `cnv_audit`.
4. Investigate the 5,077 camera marks whose named stage lacks them (such as `stg.alliance.date_night.jk_kiracarsen:CAM13`) and determine whether the game falls back to a sibling stage.
5. Read the `cam.auto.*` prototype records from the install and update `auto_camera_shot` in `crates/swtor_story/src/cutscene.rs` to use each stage's `auto_cameras` entries and stage-group numbers.

### Timeline actions requiring renderer or audio support

1. `Play VFX` (50,086 uses), `Stop Character VFX` (22,297 uses), `Play Appearance` (17,092 uses), and `Play Targeted VFX` (2,375 uses) need a cutscene particle and effect player.
2. `Play SFX` (36,135 uses), `Play SFX From Camera` (35,613 uses), `Stop Looping Sound` (2,580 uses), and `Start Looping Sound` (2,181 uses) need cutscene sound bank playback wired through `viewer_music` or the sound system.
3. `Set Dyn Piece Invisible` (16,918 uses) and `Set Dyn Piece Visible` (10,353 uses) need dynamic set piece entity tracking in the area loader and `viewer_talk`.
4. `Play Camera Shake` (7,127 uses) and `Change Hologram Mode` (2,896 uses) are emitted by `Director`, and still need visual camera offset and hologram shader behavior in `viewer_talk` and `viewer_bodies`.
5. `Adjust Auto Lighting` (2,464 uses), `Enable Continuous Cameras` (2,129 uses), and `Set Global Cloth Simulation` (1,719 uses) remain unhandled in `Director`.
