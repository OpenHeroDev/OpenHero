# Camera, Targeting, and World Interaction Specification

This document defines the clean-room functional specification for the gameplay camera, camera collision, vertical height smoothing, targeting, mouse picking, cursor actions, and world placeable interaction in OpenHero.

## Gameplay Camera

### Projection and Orientation Limits

- **Default vertical field of view.** The standard gameplay camera uses a vertical field of view of `50.0` degrees (`0.872665` radians), clamped to at most `90.0` degrees (`1.5708` radians).
- **Pitch limits.** Orbit pitch is clamped to `[-85.5, +85.5]` degrees (`[-1.49226, +1.49226]` radians).
- **Focus height.** The orbit focus sits at `1.7` meters above the character's feet.
- **Zoom range.** Mouse wheel zoom spans from `0.0` meters (first-person mode when pulled inside the `0.7` meter threshold) up to the configured maximum camera distance (default `25.0` meters, configurable up to `35.0` meters). Zoom distance eases smoothly toward the wheel target.

### Vertical Height Smoothing

To prevent abrupt vertical camera jumps on stairs, ramps, and small terrain steps, the camera tracks a smoothed focus height using four parameters:

- **Sample window:** `20` height samples.
- **Maximum height difference:** `3.0` meters before snapping.
- **Upward responsiveness:** `20.0` per second when climbing or rising.
- **Downward responsiveness:** `10.0` per second when descending or landing.

### Camera Collision and Boom Recovery

- Camera collision sweeps backward from the focus point along the camera boom using a `0.1` meter (`0.01` world unit) collision sphere radius and a `0.5` meter (`0.05` world unit) forward pullback margin from hit surfaces.
- Geometry flagged as non-colliding for cameras is excluded from camera collision sweeps.
- Pull-in toward the character when an obstacle blocks the boom is immediate so the camera never clips behind walls. Pull-out back to the desired zoom distance eases smoothly once the obstruction clears.

### Camera Steering and Smart Camera

- **Left mouse drag** orbits the camera freely without rotating the character.
- **Right mouse drag** orbits the camera and rotates the character to face the camera yaw; while right mouse is held, the keyboard turn keys (`A` and `D`) strafe instead of turning.
- **Left + Right mouse held together** moves the character forward while steering with the mouse.
- **Smart Camera (auto-pivot)** smoothly aligns the camera behind the character when moving forward or strafing without holding a mouse button. Backpedaling never auto-pivots the camera. Smart Camera can be disabled in settings.

### Action Camera

The steering rules above are for the Classic and Tactical styles. The optional action style locks the cursor, and the mouse always turns the camera. In that style the left mouse button attacks and the right mouse button blocks or aims. [`ACTION-CAMERA-DESIGN.md`](ACTION-CAMERA-DESIGN.md) describes its controls, targeting and aim mode, which are OpenHero's own and not SWTOR's.

## Targeting

- **Left-click targeting.** A short left click (cursor travel at most `6` pixels) selects the unit, conversational NPC, or interactive placeable under the cursor. Left-clicking empty ground clears the current target.
- **Cone-weighted tab targeting.** Pressing Tab cycles visible hostile targets within `40` meters, prioritizing enemies inside the camera's forward cone (`±60` degrees) sorted by angle and distance before cycling enemies outside the cone.
- **Target of Target and Focus Target.** The player can track their target's current target, assign and clear a persistent Focus Target, target themselves, and cycle nearest friendly or hostile targets.
- **Auto-target closest enemy.** Activating an offensive ability with no living hostile target automatically acquires the nearest living hostile target within range in front of the player when enabled.

## World Interaction and Cursor States

### Cursor Actions and Range States

Hovering over any targetable world entity resolves both a cursor action and a range/eligibility state:

- **Cursor actions:** `Attack`, `Talk`, `Interact`, `Loot`, `Open`, `Vendor`, `Taxi`, `Mail`, `Bank`, `GuildBank`, `Revive`, `Cast`, `Focus`, `Self`, `ZoomIn`, `Drag`, `Disassemble`, and `ReverseEngineer`.
- **Cursor states:** `Valid` (in range and usable), `OutOfRange` (usable object outside interaction reach), and `Restricted` (locked, dead, or ineligible).

### Right-Click and Interact Key Behavior

- **Short right click on an enemy** selects the enemy and activates the player's basic attack (or engages in combat).
- **Short right click on a defeated enemy** loots the corpse when within loot range (`4.0` meters).
- **Short right click on a conversational NPC** selects the NPC and opens its conversation when within interaction range (`4.0` meters).
- **Short right click or Interact key on a placeable** activates the placeable when within interaction range (`4.0` meters). Dynamic doors toggle open/closed and update their walking collision state; timed placeables run an interaction channel bar that cancels on movement or damage; mission placeables advance matching mission objectives.

### Blue Glow on Usable Objects

SWTOR draws a soft blue light on objects the player has a reason to use. The light is an extra additive draw over the object's own surfaces. It is not part of the object's material, and it is not an outline.

Two effect files in `/resources/art/fx/fxspec/selections/` describe it.

| Look | File | Colour | Strength | Fresnel at the edge | Fresnel facing the camera |
| --- | --- | --- | --- | --- | --- |
| Pulse | `selection_pulse` | .135, .311, .804 | 0.25 to 0.5 and back, 1 second each way | 3 | 0.25 |
| Under the mouse | `selection_selected`, first projector | .135, .311, .804 | the same as the pulse | 3 | 0.25 |
| Flash when the mouse arrives | `selection_selected`, second projector | .132, .312, .808 | 0 to 0.76 and back to 0 within 0.25 seconds | 2 | -1 |

The Fresnel weight is `saturate(dot(normal, view) * (facing - edge) + edge)`. All three projectors use a plain white picture, light both sides of a surface and have no fade with distance. A third file, `selection_highlighted`, belongs to characters under the mouse.

An object pulses when its record does not forbid it, no conversation is open, and one of these is true.

- Everyone can use the object at any time. The value 4 in the record's `plcPropState` number says so.
- The object offers a mission.
- The player can use the object now, and a mission's current task needs it.
- The player can use the object now, and it holds loot.
- The player can use the object now, and it gives a codex entry that the character does not have.

The record's `plcTemplateNoGlow` field forbids the pulse. Mailboxes set it. It does not stop the light under the mouse.

An object that is a single model glows as a whole. An object with a `dyn.` record glows only with the rows whose number for the present state contains the value 64. The communications console of the Esseles has that value in its state `On` and not in its state `Off`.

OpenHero draws each glowing model once more with the projector material (`crates/openhero/src/object_glow.rs`). The rules are in `crates/swtor_story/src/placeables/glow.rs`. All objects with the same look share one material, so they pulse together, while in SWTOR each object starts its pulse at its own moment. In the action camera, the object that the Interact key would use counts as the one under the mouse. Harvesting nodes do not pulse yet.

## Restored Camera Settings and How to Re-Enable the Binary-Pass Settings

Interactive testing showed that vertical focus height smoothing (`HeightSmoother`) lagged behind the player during upward movement such as jumping and climbing stairs. To keep the camera locked to the character while moving upward, the gameplay camera settings below were restored to OpenHero's previous defaults while keeping `HeightSmoother`, `BoomState`, and `viewer::camera_view_smoothed` compiled and tested in place.

The field of view (`50.0` degrees) and pitch limit (`±85.5°`) do not affect the smoothing, so they use the binary-pass values again.

| Setting | Restored Default | Binary-Pass Value | File |
| --- | --- | --- | --- |
| Orbit focus height (`EYE_HEIGHT`) | `1.6` meters | `1.7` meters | `crates/play/src/camera.rs` |
| Minimum wheel zoom (`camera_zoom_min`) | `1.5` meters | `0.0` meters | `crates/tuning/src/sets.rs`, `data/tuning/movement.txt` |
| Maximum wheel zoom (`camera_zoom_max`) | `12.0` meters | `25.0` meters | `crates/tuning/src/sets.rs`, `data/tuning/movement.txt` |
| Frame camera evaluator | `camera_view(&g.rig, feet, &walk.collision)` | `viewer::camera_view_smoothed(&g.rig, feet, &walk.collision, &mut g.camera_height, &mut g.camera_boom, time.delta_secs())` | `crates/openhero/src/combat_input.rs` |

### How to Revert Back to the Binary-Pass Camera Settings

1. In `crates/play/src/camera.rs`, set `EYE_HEIGHT = 1.7`.
2. In `crates/tuning/src/sets.rs` and `data/tuning/movement.txt`, set `camera_zoom_min` to `0.0` and `camera_zoom_max` to `25.0`.
3. In `crates/openhero/src/combat_input.rs` (`sync`), replace `camera_view(&g.rig, feet, &walk.collision)` with `viewer::camera_view_smoothed(&g.rig, feet, &walk.collision, &mut g.camera_height, &mut g.camera_boom, time.delta_secs())`.
4. Rebuild the viewer with `scripts/viewer-quick.sh`.

