# Plan for item G1: effect and node lifetimes from the client's rules

> This is a plan from December 2026, not the current state. The made-up node lifetimes it replaces are gone, according to the 2026-12-21 update in [FX-PARITY-HANDOFF.md](FX-PARITY-HANDOFF.md#2026-12-21-update-on-main). Its handover checks were not checked again. The module it calls `swtor_world::fx` is now `swtor_combat_data::fx`. See [FX-SCRIPT-RUNNER-PLAN.md](FX-SCRIPT-RUNNER-PLAN.md) for what remains.

Item G1 replaces OpenHero's guessed effect and node lifetimes with the rules the client follows. The rules are recorded in `FX-PARITY-AUDIT.md`, under unknown 5. This plan lists what changes, in what order, and what must be checked before the change is handed over.

## 1. The two questions, now answered

Both questions were answered in the client. The answers are recorded in the audit.

1. **Live particles after a removal.** Removing an effect removes its particles on the next frame. This is inferred, because one step of the removal was not read to its end. Stopping an emitter is different. A `NORMAL` or `FADEOUT` emitter stops spawning, and its live particles finish their lifespans. A `HIDE` emitter loses its particles at once.
2. **Nodes that stop themselves.** Only the transformer stops itself, when its transform finishes. The transform arc and the model fader raise their stop event when they finish, without stopping. Every other node class stops only through its stop trigger.

The first answer raised a check, and a census ran. 11,660 of the 20,655 appearance scripts wait on neither a caster animation nor a projectile. These scripts play 6,753 effects without a master timeout, and 4,236 of those effects loop. Most of the scripts are buffs, debuffs, loops, ticks, passives, stuns and shields. The client keeps them alive through a third holder: a lasting effect holds its `OnApply` appearance until the effect is removed. A second census pass read the trigger above each script in all 144,065 ability records and 108,717 effect records. It sorted the untimed effects in scripts that wait on nothing by the strongest holder their script has:

| Where the script is named | Looping | Not looping |
| --- | --- | --- |
| An effect's appearance list, with the `OnApply` flag (held by a buff or debuff) | 3,127 | 1,469 |
| Only an ability's activation | 206 | 198 |
| Only a sub-effect trigger, or an appearance list without the `OnApply` flag | 135 | 279 |
| Only an effect record, outside any trigger | 14 | 18 |
| No ability or effect names it | 687 | 472 |

So the buff hold explains about 70% of these effects. 404 effects sit in appearances that only an ability's activation plays, and nothing found so far holds them. 1,159 effects sit in scripts that no ability or effect names; other callers, such as NPC, cutscene and placeable scripts, may play them. The table covers 6,605 of the 6,753 effects; the other 148 did not match a row of the tool's output and were not traced.

## 2. The rules to implement

These rules come from the audit. Each one is observed in the client unless it is marked as inferred.

**Nodes.**

- A node stops only through its stop trigger (`_fxWhenToStop`, `_fxStopFxName` and `_fxStopDelay`). The one exception is the transformer, which also stops itself when its transform finishes.
- A transform arc and a model fader raise their stop event when they finish, without stopping.
- Stopping a `NORMAL` or `FADEOUT` emitter stops its spawning, and its live particles finish their lifespans. Stopping a `HIDE` emitter removes its particles at once.
- Removing an effect removes all its nodes and their particles on the next frame. The particle part is inferred.
- Starting and stopping use the same delay rule. A delay above zero waits that long. Otherwise the action happens at once.

**Groups.**

- A group's timer type decides what its fire rate does. A `NEVERFIRE` group never fires. A `ONESHOT` group stops itself when its fire-rate timer fires. A `TICKER` group raises a tick event each time its fire-rate timer fires.
- The fire-rate timer starts when the group starts, and it first fires one fire-rate period later. The master group follows the same rule.
- A group whose fire rate is 0 never starts its fire-rate timer. A `TICKER` group with a fire rate of 0 never ticks, and a `ONESHOT` group with a fire rate of 0 never stops itself.
- A `TICKER` timer fires at most once per frame. After it fires, its next time is the first whole period after the current time, so a long frame drops the ticks it skipped instead of replaying them.
- The fire rate is used as written. The client does not clamp it.
- The client ignores the master's `_fxControlScript` field. A control script never starts, stops or times a tick.
- A group's timeout only raises the timeout event. It does not stop the group, and it does not stop the group's children.
- Stopping a group raises its stop event and cancels its fire-rate timer. It does not stop its children, and it does not cancel its timeout.

**The master group and the whole effect.**

- When the master's timeout passes, the client cancels every node's timers, raises the timeout event and destroys the effect.
- When the master stops, it raises its stop event. If no timeout is pending, the effect is destroyed 5 seconds later.

**Appearances.** An appearance is one run of an ability's appearance script. In OpenHero, each effect cue (an ability's use, or its hit) stands for one appearance.

- After an appearance's steps have run, the appearance ends at once, unless it is waiting on a caster animation or a projectile.
- An appearance that played a caster animation ends when one of these happens:
  - The animation action finishes. Its effects end in the usual way.
  - The caster starts another ability's animation. Its effects end at once.
  - The ability's activation ends, for an ability with a cast or channel time. Its effects end in the usual way if the ability succeeded, and at once if it failed or was interrupted. That the time checked is the cast or channel time is inferred.
  - The caster dies, or is interrupted, stunned or knocked back. Its effects end at once. Which caster events the client uses here was not found, so this list is inferred.
- An appearance that launched a projectile ends 1 second after the projectile arrives. Its effects end in the usual way.
- An `OnApply` appearance of a lasting effect, such as a buff or a debuff, is held until the effect is removed. Its effects then end in the usual way. That the hold ends when the effect is removed is inferred.
- An `OnRemove` appearance ends as soon as its steps have run.
- Ending effects in the usual way means this: an effect with a master timeout keeps running until the timeout destroys it, and an effect without one is removed at once.
- Ending effects at once means every effect of the appearance is removed at once.
- The `StopFX` command removes the effect stored under its handle at once.

## 3. Changes, in order

Each step builds and runs on its own, so a mistake can be found at the step that made it.

1. **Appearance data.** The ability script mapper records, for each appearance script, whether it plays a caster animation and whether it launches a projectile. The armory stores this with the ability's resolved effects for its use and its hit. The ability reader now also records where each script is named: the ability's activation, a sub-effect and its triggers, or an effect's appearance list with its `OnApply` flag (done).
2. **Appearance runtime.** A new appearance record is kept for each effect cue. It holds the caster, the ability, the effects it started, and what it waits on. The effect graph removes an effect when its appearance ends, by the rules in section 2. (done). Each resolved effect now records its script and what that script waits on: a caster animation, a projectile, or the lasting effect of an `OnApply` appearance list. Each script of an effect cue starts one appearance. An effect whose appearance is known no longer uses the guessed run time. These signals end the holds:
   - The body driver reports when a caster starts an ability animation, when that animation finishes, and when a death, stun or knockdown cuts it short. Starting another ability's animation ends the previous one at once.
   - A broken cast, an interruption or a death ends the caster's animation holds at once.
   - A projectile hold ends 1 second after a projectile mover of the appearance arrives, or 1 second after the ability's hit. Without either, it ends after 5 seconds, which is OpenHero's own bound.
   - A buff hold lasts while the fight shows the ability, or its debuff, running on the holder. If the fight never shows it within 0.5 seconds, the hold falls back to the recorded buff duration, which is OpenHero's guess.
   - An appearance does not end before every one of its effects has started.
   - No hold lasts more than 120 seconds, which is OpenHero's own bound.

   Effects without a known script, such as the projectile fallback and actor effects, still use the guessed run time. Beams, continuous emitters and sub-spawners of channels are still removed by the older stop list.
3. **Appearance end signals.** OpenHero's game already raises events for a broken cast, an interruption and a death. The plan adds these signals:
   - the end of the caster's ability animation, from the body animation player;
   - the start of the caster's next ability animation;
   - the end of a cast or channel, with its success or failure;
   - the arrival of each projectile, with the 1-second wait after it.
   - the application and removal of each buff and debuff, with the trigger of each of its appearances.
4. **Master and group rules.** The effect graph follows the master and group rules in section 2. A group timeout no longer stops the group. A stopped master is destroyed after 5 seconds instead of 1.5 seconds. (done). The effect graph now also reads the master's own stop trigger, its stop node, delay and tick. A `ONESHOT` group or master stops itself when its fire-rate timer fires, and a `TICKER` group raises ticks that carry its name. An authored master timeout destroys the effect when it passes. An empty stop trigger now never fires, and an empty timer type now reads as `ONESHOT`. Two legacy paths remain. Masters with a timeout that OpenHero's projectile code made up still end by the guessed run time. Masters without their own timer still get OpenHero's guessed ticks for channels and named control scripts. A group with a fire rate of 0 arms no timer, because what the client does in that case was not read.
5. **Node rules.** The guessed node lifetimes are removed. (done). Models, projectors, lights and lightning nodes no longer raise stop, timeout and expire events after their duration, and emitters no longer raise them after their particle lifespan. A node now stops only through its stop trigger. A `HIDE` emitter's particles are removed when it stops, and a `NORMAL` or `FADEOUT` emitter stops spawning while its live particles finish their lifespans. Nothing raises a node's `ONEXPIRE` trigger any more, because what raises it in the client was not found (audit item G4). The transformer's self-stop and the finish events of the transform arc and the model fader were not changed, and they were not re-audited in this step.
6. **`StopFX`.** The script's `StopFX` command removes the effect stored under its handle at once, at the time of its step. It replaces the current timed stop. (done). The live script runner does this. The timed stop field, which nothing set any more, is removed.
7. **Sound guard.** The guard that keeps guessed lifetimes from cutting looping sounds is removed, because no guessed lifetime remains. (done).
8. **Effects that nothing holds.** (done). An effect started by a script always has an appearance while its run is live. The effects without one are the voice and weapon carriers and the effects of a run's end steps. Before, these lived for a guessed run time of 4 seconds, or the master timeout clamped to between 0.5 and 6 seconds. Now an effect with an authored master timeout ends by the master rule. Any other one is removed after its start events have had one whole frame to run and no delayed start action still waits. This is inferred from the rule that an effect without a timeout is removed at once when its appearance ends.
9. **Buff holds without a guessed duration.** (done). A buff hold now lasts while the fight shows the ability's lasting effect on the holder. The fight shows it through its effect list, and through the guard, stun and slow states while the ability gives that state. The recorded buff duration that the hold fell back on is removed. If the fight never shows the effect within 0.5 seconds, nothing holds the appearance.
10. **Cast and channel ends.** (done). When a caster's cast or channel ends, for any reason, the appearances of that use begun before that frame that wait on the caster's animation end in the usual way. The body also stops its looping ability clip.

## 4. Legacy code that this change replaces

Each of these is removed in the step named. Anything not removed is listed in the handoff.

| Legacy code | What it does now | Step |
| --- | --- | --- |
| The run-time table at effect spawn | Guesses each effect's run time from the cast time, the channel time, the buff time, the master timeout, or 4 seconds. Clamps them to between 0.3 and 16 seconds. | 2 and 8 (removed) |
| The effect's maximum age and the 1.5-second stop grace | Ends an effect when its guessed run time passes. | 2 and 4 |
| The effect stop list | Removes only channel effects when a cast is broken or interrupted, and every effect when a unit dies. | 3 |
| The projectile arrival shortcut | Ends a projectile effect 0.15 seconds after its mover arrives. | 3 |
| Group timeouts that raise a stop event | Stops a group when its timeout passes. | 4 |
| Node timeouts from model, projector and light durations and from emitter particle lifespans | Ends a node after a guessed time. | 5 (removed) |
| The timed stop from `StopFX` | Stops an effect at a fixed time after the cast starts. | 6 (removed) |
| The guessed-end guard on sound stops | Keeps guessed lifetimes from stopping sounds. | 7 (removed) |
| The recorded buff duration | Holds a buff's effects for the aura time when the fight never shows the buff. | 9 (removed) |

These paths were left by G1 and have since been replaced:

- The tick rates guessed from control script names (`LightsaberSparks`, `Hatred` and `effFxControlScript`) are removed. The client ignores the control script.
- The tick rate guessed for channels, between 0.25 and 1 second, is removed. So are the 0.5-second default tick for a `TICKER` master with a fire rate of 0, and the clamp of an authored fire rate to between 0.08 and 5 seconds.
- The cutscene stop now stops the effect's master group. The effect's stop nodes start, and the effect is destroyed 5 seconds later unless its timeout is still pending. That the cutscene command uses the master's stop is inferred.
- The projectile arrival shortcut is removed. A projectile's effects end with its appearance, 1 second after the projectile arrives.
- The made-up master timeouts that the projectile adapter wrote for `PlayProjectile` effects are removed. The authored timeout stays.
- The 1.5-second stop grace is removed.
- The effect stop list now only ends the caster's appearance holds. A failed activation or a death ends those appearances at once, and their effects with them.
- Area, cutscene and actor effects run until their master timeout passes or until they are stopped. They no longer have a separate run time.
- The guessed run times of continuous emitters, sub-effect spawners and lightning beams during channels are removed. These nodes now run until their stop trigger fires or their effect is removed.

- The lightning renderer is rewritten from the client (`docs/FX-LIGHTNING-SPEC.md`). These old lightning paths are removed: the guessed beam duration, the smoke texture special case, the guessed HDR boost per bloom mode, the clamps on width, spacing, tessellation, recreate time, segment count and tile count, the sine envelope used when the envelope shape was missing, the light range change, and the extra bolts to nearby bodies. The old resolver fields that read curves at their midpoint or at one fixed time are removed too.

- Billboard particles from a `BASIC_EMITTER` file whose `EmitSpec` is a `BILLBOARD_POINT` file now use the client's emitter step, emission, motion, flipbook and colour rules (`docs/FX-PARTICLE-SPEC.md`). For these emitters, the old count limit of 24, the 0.01 to 30 second lifespan clamp, the suppression and wind colour formulas, the fixed sub-frame step, the half-life run-up, the depth bias formula, the black texture skip and the saber lifespan skip are no longer used.

These paths were left by G1 and have since been replaced on `main` (2026-12-21):

- The legacy `ResolvedEmitter` midpoint-sampled and clamped fields (`lifespan`, `lifespan_unmodified`, `buoyancy`, `drag`, `attractor_strength`, `emitter_radius`, `shell_thickness`, `spray_angle`, `light_multiplier`, `normal_curvature`, `u_pivot_offset`, `v_pivot_offset`, `trail_decay`, `trail_add_rate`, `alpha_falloff`, `far_alpha_falloff`, and `random_start_frame`) are removed from `swtor_world::fx`.
- `FxModelBatches` (`fx_batches.rs`) and the dead particle and trail functions in `fx_eval.rs` (`step_particle_motion`, `eval_billboard_rotation`, `eval_distance_scale_adjustment`, `eval_distance_rate_adjustment`, `eval_billboard_scale`, and `eval_trail_sample_color`) are removed.
- The `40.0` m range cap in `eval_light_params` (`fx_eval.rs`) and the `0.5` to `40.0` m range clamp on lightning linked lights (`lightning.rs`) are removed. Both keep only a `0.01` m positive minimum.
- `EmitFXSpec` nested effects now run with `f32::INFINITY` until the parent particle dies (`particle_sim.rs`). The `0.5` to `4.0` second and `1.5` second lifetime clamps and the `0.08` to `2.0` second and `0.033` to `1.5` second emitter interval clamps are gone.
- `resolve_projectile_fallback` removes the `10.0` to `60.0` m/s speed clamp, the `0.3` to `4.0` m arc clamp, the `0.15` to `1.2` second duration clamp, and the `1.5` second master timeout.
- Projector `_fxFalloffAngleStart` and `_fxFalloffAngleStop` scalar baking is replaced by `Curve<f32>` sampled per frame in `FxProjectorFresnel`.
- `ModelsInFxOnly` projectors now gather all `_fxModelList` nodes in the effect symmetrically regardless of start order, update `world_to_proj` per frame, and carry live `Transform` controllers.
- Saber `fx_saber` attachment orientation removes the `-Vec3::Y` flip and aligns `+Vec3::Y` along the blade. Particle quad generation in `particle_sim.rs` subtracts `UPivotOffset` and `VPivotOffset` (`center + rw * (cx - pu) + uh * (cy - pv)`).
- `AlphaRefUsesEmitterLifeSpan` now samples over the emitter's `LifeSpan` evaluated at `(0, 0, 0)` instead of `1.0` or the emitter group timeout.
- Creature `Role::Attack` fallback is restored in `viewer_bodies::driven`.

These paths still remain legacy on `main`:

- `FxTimedMesh` (`spawn_nodes.rs`, `projectors_lights.rs`, and `step.rs`) still drives `_fxModelList` nodes and ground or attached-volume projectors. Those nodes still rely on `FxTimedMesh` for transform curves, fade curves, and material updates.
- Ground projectors still build an 8x8 terrain-draped mesh (`build_terrain_projector_mesh`), and attached non-`ModelsInFxOnly` CUBE volume projectors still draw an inward box mesh (`volume`). OpenHero does not yet run full screen-space deferred decal projection onto arbitrary scene geometry.
- Ground or attached-volume projectors with animated transforms on `_layer1` still spawn a second mesh entity (`ent1`) instead of evaluating two animated projector transforms in one pass.
- `fx_light_lumens` (`fx_eval.rs`) still scales FX light intensity by `Lighting::lamp_lumens` and `OPENHERO_LAMP_LIGHT`. This scaling stays until in-game brightness is checked.
- Particle trail materials (`particle_sim.rs` and `particle_trail.rs`) still force `(D3DBLEND_SRCALPHA, D3DBLEND_ONE)` (`(5, 2)`). The client's trail material was not read.
- `resolve_projectile_fallback` (`swtor_world::fx`) still sets fallback arc duration to `(12.0 / speed_m).max(0.05)` and substitutes `10.0` m/s when `speed <= 0.0`. Both guards prevent zero-speed division when a `PlayProjectile` entry names no `.fxspec` file.
- `swtor_world::fx` still floors projector `u_tile` and `v_tile` at `0.01`. Non-positive authored tile rates (such as `-1.0`) would otherwise invert or collapse shader UVs.
- `EmitFXSpec` nested effects resolve with empty dynamic parameters (`&[]`) while inheriting the parent effect's hue via `apply_hue`. This matches fresh child effect creation without parent `@` bindings.

## 5. Checks before handover

- Audit the full diff against the rules in section 2.
- Trace five real abilities through the compiled engine, from the game event to the removal of each effect. The five abilities should cover an instant melee attack with a caster animation, a blaster or thrown projectile, a channel, a cast-time ability, and a hit appearance with no animation or projectile. For each effect, record when it starts, when its appearance ends, and when it is removed. Also record which sounds start and stop.
- Count how many of the 22,595 effects change their lifetime, and by how much, for the abilities the game loads.
- Hand the build to the user for a visual and audio check.
