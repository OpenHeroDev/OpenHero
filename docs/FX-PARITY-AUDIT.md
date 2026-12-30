# FX Parity Audit

This audit compares OpenHero's effect and combat-effect pipeline with the way SWTOR runs the same data. It was written on 2026-12-09, against `main` at commit `f8ea56e`. It lists every stage of the pipeline, what each stage does today, and every gap found. The gaps are ordered by how much they change what the player sees.

The audit used three sources. The first is the clean-room specifications in this folder. The second is the full set of game files, copied out of the archives with `crates/cli/examples/fx_dump.rs`: 36,804 particle files (`.prt`) and 22,595 effect spec files (`.fxspec`). The third is OpenHero's own source code.

## Status

See [FX-COMBAT-PARITY-AUDIT-2026-12-14.md](FX-COMBAT-PARITY-AUDIT-2026-12-14.md) for the full 2026-12-14 combat visual effects parity audit, shader and Fresnel contracts, body and plane attachment fixes, and landed milestone repairs (`M1` through `M4`) on `fix/combat-fx-parity`.

Items 1 and S1 to S8 were addressed after this audit. Abilities now play their effects through a live appearance script runner, and the server-side sub-effect conditions choose which scripts play. The fixed "use" and "hit" lists, the hand-written name tests and `epp_runtime.rs` are gone. `FX-SCRIPT-RUNNER-PLAN.md` gives the current state and the paths that remain. The rest of this audit describes the program as it was on 2026-12-09.

## Summary

Most effects look wrong because of the first two stages of the pipeline, not because of the particle math or the shaders.

1. OpenHero never runs an ability's appearance script (`epp`) at cast time. A loader picks a fixed list of "on use" and "on hit" effects for each ability when the kit is built. It picks them with ability-name and script-name tests that were written by hand. The step runner that would run the script properly exists in `openhero/src/epp_runtime.rs`, but nothing calls it.
2. OpenHero does not read the start conditions on effect nodes. In SWTOR, each node can carry a small table of conditions and value bindings (`_fxStartIF`). The conditions choose between variants of the same effect: the right hand or the left hand, a lightsaber turning on or off, trails on or off, and one node per crystal color. 18,506 nodes in the game files carry this table. OpenHero reads the table as plain text, finds nothing, and starts every variant at once.
3. OpenHero applies dynamic data (the values an ability passes to its effects) by guessing parameter names. SWTOR binds each value to the exact node field named in the node's table. The weapon color handler in OpenHero replaces the color of every emitter and model in the effect with one flat color.
4. The effect resolver reduces many animated values to one number, and it adds limits that SWTOR does not have. It limits effect lifetimes, light ranges, particle lifespans, emitter sizes and projectile speeds. Nodes also end after a length of time that OpenHero makes up, instead of ending when their stop trigger fires.

The particle physics, curve math and shader work recorded in the other specifications is mostly sound in isolation. It cannot show the right result while the stages above it feed it the wrong nodes with the wrong values.

## Pipeline stages

The runtime chain has seven stages. Each one is audited below.

1. Trigger. The combat simulation casts an ability, and the ability's appearance scripts start.
2. Script scheduling. The appearance script runs its steps when their triggers arrive, checks each step's conditions, and issues commands such as `PlayFX`, `PlayProjectile`, `StopFX` and `PlaySound`.
3. Effect binding. A `PlayFX` command loads an `.fxspec` file, passes dynamic data to it, and binds the caster, the target and bones.
4. Effect graph. The effect's node graph starts and stops nodes through its triggers, start conditions and timers.
5. Asset parsing. Particle files, curves, ranges and node fields are read.
6. Simulation. Particles, trails, lightning, transforms, lights and projectors are stepped each frame.
7. Rendering and side effects. Particles, trails and lightning are drawn, and sounds and camera shakes play.

## Stage 1 and stage 2. Trigger and script scheduling

What OpenHero does today:

- `armory::ability_clips_and_fx` runs once for each ability when a kit is built. It reads the ability's scripts and builds two fixed lists of resolved effects, one for "use" and one for "hit". These lists are stored with `set_ability_fx` and played by `fx::graph` when the simulation sends a cast cue or a hit cue.
- Steps are filtered once, at load time, by `step_passes_raw`. This filter always drops steps that need a death blow, being out of combat, cover, stealth or a mount. It keeps a combat-result step only if the result list includes the values 1 or 32. So critical hits, misses, parries, deflects and dodges never get their own effects.
- The "Else" condition (29) is only compared with the step just before it.
- Scripts are kept or dropped by tests on their names. These names are tested: `mid_range`, `long_range`, `short_range`, `marauder`, `sentinel`, `_lod`, `armorpiercing`, `plasmaclip`, `ionclip`, `combatsupport`, `combat_support`, `supercharged`, `_double`, `_real`, `_burst`, `no_charge`, `.skill.`, `flash_grenade`, `resonating_restitution`, `forbidding_fervor`, `enduring_bastion`, `.channel_end`, `force_stun` with `force_slow.debuff`, and `distraction`.
- Some abilities get rules of their own. `force_armor`, `static_barrier`, `force_wall`, `force_barrier`, `saber_ward.buff` and `evasion.cast_loop` are treated as self shields. `jedi_knight.sweep` and `sith_warrior.smash` are treated as area casts. Effects named `target_reticle_gtaoe` and `ordnance_onslaught_rocketbackpack` are always dropped, and effect `250` is dropped from Force Lightning.
- An effect counts as a hit effect if its script is not one of the ability's own scripts, unless the script name matches one of twelve caster-script patterns, such as `.cast_instant`, `.channel_` and `_cast`.
- Projectile travel time is estimated as 12 metres divided by the projectile speed, limited to between 0.15 and 0.9 seconds.

What SWTOR does: the appearance script runs live for every cast. Steps without a trigger run when the script starts. Other steps wait for caster animation notes, target animation notes, projectile collision, projectile proximity, projectile timeout, or the end of the script. Each step's conditions are checked when the step runs, against the real state of that cast.

Gaps:

- **S1. The script step runner is not used.** `EppRuntimeInstance` in `openhero/src/epp_runtime.rs` has trigger maps, condition checks, rolls and shared counters. Nothing in the program creates one.
- **S2. Animation-note timing is not driven by the script.** Effects are split into "use" and "hit" instead of firing on the note each step names.
- **S3. Combat-result conditions are fixed at load time.** Critical, miss, parry, deflect and dodge variants never play.
- **S4. State conditions are fixed at load time.** These are death blow, combat state, cover, stealth, mount, body type, weapon type, class, target exists and target is caster.
- **S5. `RandomChance` (30), `Roll` (9), `SetVar` (21) and `IncrementSharedVar` (4) do not run.** So effects that alternate or pick at random always pick the same variant, or play every variant.
- **S6. `StopFX` (11) is not tied to the `PlayFX` handle it names.**
- **S7. Hand-written rules for each ability and script name** stand in for the script's own logic. Every rule listed above has to be removed once the step runner is live.
- **S8. The test `traces_five_live_abilities_end_to_end`** in `swtor_world/src/fx.rs` only checks that numbers are finite. It does not run the compiled engine pipeline, and it does not check timing, positions or colors.

## Stage 3. Effect binding and dynamic data

What OpenHero does today: `ResolvedFx::apply_params` compares each dynamic-data name with a fixed list of names, such as `@stop_delay`, `@fxduration`, `@color`, `weaponcolor` and `@fxdiffusecolorfloor`. When a color name matches, it replaces the color curve of every emitter and the color of every model in the effect. Named colors are turned into colors chosen by hand, for example red becomes (1.0, 0.15, 0.12).

What the game data shows: an effect node's `_fxStartIF` field is a table of key and value pairs, not an expression. A key that starts with `@` binds a dynamic-data value to one field of that node. For example, `@fxTintColor` binds to `_fxTintColor`, and `@Color` binds to `_fxDiffuseColor` on some nodes and to `_fxProjectionColor` on others. A key without `@` is a condition. For example, `WEAPONHAND = RIGHT` or `WEAPONCOLOR = RED`.

The count of table entries across all 22,595 effect files is listed in the appendix. These are the most common:

| Entry | Kind | Count |
| --- | --- | --- |
| `TRAILS = TRUE` | Condition | 2,172 |
| `ON = TRUE` | Condition | 2,024 |
| `OFF = TRUE` | Condition | 1,963 |
| `ON = FALSE` | Condition | 1,774 |
| `@fxAttachBone` to `_fxAttachBone` | Binding | 1,591 |
| `@fxScale` to `_fxScale` | Binding | 1,588 |
| `WEAPONHAND = RIGHT` | Condition | 1,080 |
| `WEAPONHAND = LEFT` | Condition | 1,046 |
| `@fxAttachPosition` to `_fxAttachPosition` | Binding | 831 |
| `@fxStartDelay` to `_fxStartDelay` | Binding | 721 |
| `@AttachBone` to `_fxAttachBone` | Binding | 686 |
| `@fxTimeOut` to `_fxTimeOut` | Binding | 377 |
| `@trDuration` to `_trDuration` | Binding | 347 |
| `FIRE = TRUE` | Condition | 146 |
| `POWER = 3` | Condition | 74 |
| `WEAPONCOLOR = RED` | Condition | 53 |

Gaps:

- **B1. `_fxStartIF` is read as plain text.** `fxspec.rs` reads it with `str_field`, so the key and value pairs are lost. `graph::eval_start_if` then checks the text against a made-up expression grammar (`!`, `==`, `!=`, `HASTARGET`). Because the text is empty, every node passes, and every variant starts.
- **B2. Only group nodes keep `_fxStartIF` at all.** Emitters, models, lights, projectors, lightning, sounds and transformers carry the table in the game files, but the parser drops it.
- **B3. Dynamic data is matched by name, not bound to a field.** Values for `@fxScale`, `@fxAttachBone`, `@fxAttachPosition`, `@fxAttachRotation`, `@fxStartLocBone`, `@fxTargetBoneName` and the others need to reach the one field their node names.
- **B4. The weapon color handler recolors the whole effect** and ignores `_fxUseHue`. In SWTOR, the crystal color picks a variant through `WEAPONCOLOR` conditions, or reaches the nodes that ask for a hue. It does not recolor smoke and sparks that were authored in fixed colors.
- **B5. The sources of the condition values are not known yet.** The values `ON`, `OFF`, `TRAILS`, `WEAPONHAND`, `FIRE` and `POWER` have to be supplied by the caller of the effect. Our notes do not record which client code supplies them. Lightsaber and weapon effects are the likely callers.
- **B6. Projectile fallback effects are made up.** `resolve_projectile_fallback` builds an effect when the named one fails to resolve, with speeds limited to between 10 and 60 m/s and arc heights to between 0.3 and 4 m.

## Stage 4. Effect graph

What OpenHero does today: the graph handles all 17 trigger values by name. Nodes, lights, lightning, projectors and models end after a `duration` that the resolver makes up.

Gaps:

- **G1. Node lifetimes are made up.** The resolver gives each node a duration taken from its group timeout, cut to at most 4 seconds for models, projectors and lights and 2.5 seconds for lightning. A node with no timeout gets 0.8 seconds for a model, 0.35 seconds for a light and 1.2 seconds for lightning. In SWTOR a node lives until its stop trigger fires. Looping and channelled effects are cut short, and short flashes can last too long.
- **G2. Projector lifetimes are limited again at spawn.** One path limits them to between 0.12 and 0.6 seconds, and another to between 0.18 and 4 seconds.
- **G3. Fade curves are stretched over the made-up duration** when they have no cycle length of their own.
- **G4. The trigger sources need a behavior check.** The names `ONCOLLIDE`, `ONEXPIRE`, `ONLOSTTARGET`, `ONANIMATIONNOTE`, the five transform triggers and the two model-fader triggers are matched, but this audit did not trace each one firing on a real effect. They are not counted as covered.

## Stage 5. Asset parsing

Gaps in the curve and range parser (`fmt_swtor/src/fxspec.rs`). The counts come from sorting every value in the 36,804 particle files by its format. The full table is in `census/fx-prt-value-formats.txt`.

- **P1. Color two-stage curves keep only the first stage.** `parse_color_curve` drops every emitter-age slice after the first. A two-stage curve changes over the emitter's lifetime as well as over each particle's lifetime. 1,456 `DiffuseColor` values, 16 `ParticleHueColors` values, 13 `AnimatedTintColor` values and 5 values for each of `TrailColor1` to `TrailColor4` use this format. The two-stage parsers `parse_*_curve_2d` exist, but no runtime code uses them.
- **P2. Plain random ranges are often reduced to their midpoint.** In SWTOR each particle or light draws its own value. These counts are particle files with a range value that OpenHero reduces to its midpoint: `Size2D` 5,485, `EmitFrequency` 1,557, `XScale2D` 1,332, `YScale2D` 1,215, `Buoyancy` 804, `Drag` 199, `SprayAngle` 82, `AttractorStrength` 25, `Height` 20, `ShellThickness` 8, `DomeAmount` 4 and `NormalCurvature` 1. Ranges inside vectors (`EmitterRadius` 212, `Motion` 114, `AttractorPosition` 57, `EllipsoidRadii` 4 and `BoxSize` 7) are reduced the same way. Light `_fxIntensity` ranges are reduced too. Rotation, rotation speed, lifespan, starting speed and trajectory are drawn for each particle correctly.
- **P3. Procedural values are never parsed.** The game files use Perlin noise values written as `P(octaves)<...>` and sine values written as `~SINE(min=...,max=...,...)`. These are used by `YScale2D` 13 times, `Size2D` 11 times, `DeltaRotation2D` 7 times, `XScale2D` 5 times, `EmitFrequency` 2 times, and `InitialRotation2D`, `Buoyancy` and `Drag` once each. The types `PerlinParameter` and `TrigonometricParameter` exist in the parser, but nothing builds them from text, and the runtime never uses them. Those values fall back to defaults.
- **P4. Sizes and scales are read at fixed curve times.** `XScale2D` and `YScale2D` are read at 25% of their curve for the base scale. Death bursts read their color and scale at 25% of the curve too.
- **P5. Two parser faults never occur in the game data.** `parse_scalar_curve` cannot read a two-stage curve, and any curve keyframe that holds a random range makes the parser return nothing. No particle file uses either format, so these faults do not change any effect today.

Gaps in the effect resolver (`swtor_world/src/fx.rs`), where a value is cut down or replaced:

- **R1. Light colors are read at the halfway point of their curve** and kept constant. Light intensity and range are kept constant too. In the effect files, 876 light colors, 440 light intensities and 60 light ranges are curves, so all of that animation is lost.
- **R2. Light range and intensity are scaled by the average brightness of the light's ramp, illumination and falloff textures.** This rule is made up. The range is then limited to between 0.25 and 30 m. Lights that affect characters but not models or terrain have their range cut to at most 4.5 m. A ramp texture with "edge" in its name adds 15% intensity.
- **R3. Light `_fxUseHue` is not read** (627 lights set it to true).
- **R4. Projector color intensity is read at the halfway point of its curve** and limited to between 0.1 and 8. A made-up Fresnel boost is multiplied in.
- **R5. Particle lifespans are limited to between 0.04 and 12 seconds**, and to between 0.05 and 5 seconds in a second path. 52 particle files give a lifespan of `1e+014` seconds, which means the particle never dies of age. OpenHero kills those particles after 12 seconds.
- **R6. Emitter radii are limited to 12 m**, and particle speed and trajectory to 25 m/s in each direction.
- **R7. Trail decay is limited to between 0.05 and 1.5 seconds**, and the trail add rate to at most 0.25 seconds.
- **R8. Trails keep 2 of their 4 corner colors**, and a head color that is fully transparent black is skipped. 253 particle files author `TrailColor1 = #0,0,0,0` so the trail fades in from its head. OpenHero draws that trail solid instead.
- **R9. Death-burst children (`EmitAtDeathSpec`) are reduced to one texture, one color, one lifespan and one scale.** Their lifespan is limited to between 0.08 and 1.5 seconds. In SWTOR the child is a full particle system.
- **R10. Camera distance limits are bent.** `MaxDistanceFromCamera` is limited to between 10 and 5,000 m, and `MinDistanceFromCamera` to at most 20 m.
- **R11. Soft-particle depth and sharpness are limited** to between 0.05 and 2 m and to between 0.05 and 4.
- **R12. Lightning fields are limited.** Tension is limited to between 0 and 10, tessellation distance to between 0.15 and 5 m, and control-point spacing to between 0.25 and 10 m.
- **R13. Sizes have a floor.** Billboard size and scale are kept at 0.01 or more in HeroEngine units, which is 10 cm. Particles that are authored to shrink to nothing stay visible.

The full list of every limit in the FX code, 335 lines in all, is in the appendix. Each one has to be checked against the client before it stays.

## Stage 6 and stage 7. Simulation and rendering

The curve math (`eval_curve`), the Gaussian range sampler, Perlin and trigonometric parameters, particle physics, collision responses, emitter shapes, billboard orientation, distance scaling and the bloom table match the clean-room specification as written. This audit read that code but did not trace it on real abilities in the running engine. These parts are not marked as covered until stages 1 to 5 feed them real data and a trace confirms the result.

## Unknowns that need research in the client

These items are not recorded in our notes. Each one has to be checked in the client binaries, with the raw findings kept in the private binary notes, before code is written:

1. **The exact rules of the `_fxStartIF` table.** This includes how a condition compares (case, an empty value, a missing key), and whether a binding replaces the field or combines with it.
2. **Where the condition values come from.** These are `ON`, `OFF`, `TRAILS`, `WEAPONHAND`, `FIRE`, `POWER` and `WEAPONCOLOR`.
3. **How hue reaches a node that sets `_fxUseHue`.** This covers which values the crystal color or dye sets, and whether they feed `ParticleHue0..3`, the tint, or both.
4. **How `Size2D`, `XScale2D` and `YScale2D` combine,** and how a range inside a curve keyframe is drawn (once for each particle, or again each frame).
5. **How a node's life ends** when no stop trigger fires, and how group timeouts apply to their child nodes.
6. **How child emitters behave.** This covers `EmitSpec`, `EmitAtDeathSpec` and `EmitFXSpec` children, `LinkChildren` and `ChildrenInheritMomentum`.

## Research results

This section records what has been learned about the unknowns so far. Each statement is marked as observed or inferred. An inferred statement is a conclusion from data counts or indirect evidence, and it still needs confirming.

### Unknown 1. The `_fxStartIF` table

- Every node type can carry a `_fxStartIF` table, not only groups. The table is a list of key and value pairs. (Inferred.)
- When an effect plays, the caller passes a set of dynamic-data pairs. A key that starts with `@` is a binding. Every other key is a condition value, which is stored once for the whole effect. If the same key is passed twice, the first value is kept. (Observed.)
- When a node's start trigger fires, the node checks its condition entries. It skips entries whose key starts with `@`. Each other entry needs a condition value with the same key, and the two values must match exactly, including letter case. If a key is missing or a value differs, the node does not start. (Observed.)
- A node checks its conditions only when its `_fxCheckDynData` field is true. (Inferred. In the game data, 9,707 nodes with conditions set this field to true, and 168 set it to false.)
- An entry whose value is empty is never stored, so it sets no condition. (Inferred. The client stores an entry when it reads the value's text, and an empty value has no text. In the data, 32 effects list `WEAPONCOLOR` only with no value, and none of them also holds a colored variant.)
- A binding entry names a field of the node. The value passed for the `@` key is written into that field. A node also applies bindings only when `_fxCheckDynData` is true. (Inferred.) The written value replaces the field's authored value. (Inferred.)

### Unknown 2. Where the condition values come from

- Appearance scripts never pass `ON`, `OFF`, `TRAILS` or `WEAPONHAND`. (Observed in all 20,655 appearance scripts.)
- Six of the game's compiled client scripts contain these words. They handle weapon stance, weapon sockets, the right-hand melee weapon and mount flourishes. (Observed.)
- The effects that test these values are mostly the weapon effect rig that equipped weapons play, plus eye glows, explosions, holo calls and test mounts. (Observed.)
- A client script sets these values on each equipped weapon's effect when the weapon is turned on or off. (Observed in the decompiled script.) The script uses two inputs. The first says whether the weapon is active. The second appears to ask for trails only. (Inferred.) The values it passes are:
  - Active weapon: `ON=TRUE` and `TRAILS=TRUE`.
  - Active weapon, trails only: `ON=FALSE` and `TRAILS=TRUE`.
  - Inactive weapon: `OFF=TRUE`.
  - Inactive weapon, trails only: `TRAILS=TRUE`.
- The same script sets `WEAPONHAND=LEFT` for an offhand weapon and `WEAPONHAND=RIGHT` for every other weapon. (Observed.)
- When a weapon fires, the script plays the weapon's effect again with only `FIRE=TRUE`. (Observed.)
- Appearance scripts do pass a smaller set of condition keys themselves. The most common are `ITEM`, `ONES`, `THEME`, `WEAPONCOLOR`, `PROJECTOBJECT`, `FXTRAILRT`, `FXTRAILLT`, `COLOR`, `POWER` and `ATTACKSIDE`. The tool `crates/cli/examples/epp_params_census.rs` prints the complete list.

### Unknown 3. Effect hue

- The game has a table of 172 named hues, `tbl.fxhuecolors`, at `/resources/server/tbl/fxhuecolors.tbl`. Each row has a name, such as `AMETHYST`, and a color gradient written in the same curve syntax as particle colors. (Observed.)
- The request that plays an effect can carry a hue name. The client looks the name up in the table when the effect starts, and the whole effect shares that one hue. (Observed.)
- A model node with `_fxUseHue` set applies the effect's hue to its material. Particle systems also receive the effect's hue. (Observed for the hue reaching both node kinds. Inferred for the field name `_fxUseHue`.)
- The way a gradient becomes the four particle hue shader colors has not been traced yet. (Inferred that the gradient's keys feed those four colors.)
- Other game data fields can also choose a hue, including a hue override on effects, an area-effect color, the item appearance's effect and default color, a weapon color, and a mount's hue source (default, none, or the captain's or occupant's color crystal). How these combine has not been traced yet.

### Unknown 4. Particle size

- A particle's size comes from `Size2D`, evaluated at the particle's age over its lifespan. A particle file without `Size2D` uses a size of 0.01. (Observed.)
- A size below 0.00001 becomes 0. A size above 1000 becomes 1. (Observed.)
- `Size2D` is evaluated again every frame when `ResizeEachUpdate` is on, which is the default. Otherwise it is evaluated once, at birth. (Observed.)
- `XScale2D` and `YScale2D` scale the size along the two quad axes. They are re-evaluated every frame when `ScaleEachUpdate` is on, which is the default. Otherwise they are evaluated once, at birth. (Observed.)
- The scales apply only when the file sets both of them. A file that sets only one has a scale of 1 on both axes. (Observed.)
- The quad's width is `Size2D` times `XScale2D`, and its height is `Size2D` times `YScale2D`. (Inferred from the bounding radius, which is the larger scale times the size.)

### Unknown 5. Node lifetime and effect end

Researched on 2026-12-10. The counts come from the 22,595 effect files. The node counts were made with `crates/cli/examples/node_stop_census.rs`.

**Start and stop delays (observed).** Every node starts and stops through the same two steps. When the node's start delay is above zero, the client waits that long and then starts the node. Otherwise it starts the node at once. The stop works the same way with the stop delay. The client's effect timers count in milliseconds.

**Group timers (observed).**

- `_fxTimerType` controls only the fire-rate timer. It does not control `_fxTimeOut`.
- A `NEVERFIRE` group has no fire-rate timer.
- An `ONESHOT` group stops itself when its `_fxFireRate` period has passed since it started.
- A `TICKER` group adds one to its tick count every `_fxFireRate` period and raises a tick event with that count.
- When a group with `_fxTimeOut` above zero starts, a timeout timer starts too, whatever the timer type is.
- When the timeout passes, the group raises its timeout event and does nothing else. The group does not stop, unless one of its own stop triggers listens for that timeout event.
- When a group stops, it cancels its fire-rate timer and raises its stop event. It does not stop its child nodes itself. Each child stops only through its own stop trigger. It does not cancel its timeout timer either.
- An empty `_fxTimerType` means `ONESHOT`. (Observed as the value a new group is given. That this is the default for a group whose file leaves the field out is inferred.)

**How the whole effect ends (observed).** The master node is a group with three extra rules.

- When the master node's `_fxTimeOut` passes, the master raises its timeout event, cancels every group's timers, and the effect is destroyed. The master timeout is therefore the effect's hard lifetime.
- When the master node stops, it raises its stop event to every node. If no timeout is pending, it then starts a 5-second timeout. When that timeout passes, the effect is destroyed. This gives particles and sounds 5 seconds to finish. If the master's authored timeout is still pending, that timeout is kept instead.
- An `ONESHOT` master stops itself after its fire-rate period, like any other `ONESHOT` group.

**How nodes are matched by name (inferred).** A node stores the names of the nodes it waits on as a hash of the exact text, with no case folding. That a node's own name is hashed the same way was not read. If it is, a trigger only matches a name with the same letter case. OpenHero currently compares names without case.

**What the data says about stop triggers.** Almost every node ends through a stop trigger. Of the nodes that can start, 155,050 emitters, 43,198 models, 4,957 projectors, 4,458 lightning nodes and 2,013 lights stop on the `ONFXSTOP` event of a group. Another 48,600 emitters, 13,172 models, 2,934 projectors, 1,094 lightning nodes and 705 lights stop on the `ONFXSTOP` event of the master node. 39,936 groups also stop on the master node's stop. The full table is printed by the census tool.

**Effects that cannot end themselves.** 13,897 of the 22,595 effects have no master timeout, no `ONESHOT` fire rate above zero, and no master stop trigger that can fire on its own. In most of them, the master's stop trigger names `Testing FX `, and no node in those files has that name. 37 more effects have no timeout and a master stop trigger that names another node, so they end only if that node raises the event.

**Who ends an effect that cannot end itself (observed).** The client was not seen ending an effect because all its nodes had finished. The caller ends it instead.

- When an appearance script runs `PlayFX`, the client plays the effect and gets an effect id back. The looping flag is not passed to the effect. If the command names a handle, the id is stored under that name.
- The id is also registered with the appearance that played it.
- `StopFX` looks up the id stored under its handle and ends that effect at once. Ending an effect at once blocks every further node start and trigger in it, and then removes the effect. (A hold flag can keep a blocked effect in place. What sets that flag was not found.)
- When an appearance ends, the client ends the effects registered with it, in one of two ways:
  - In the usual way, an effect that has a master timeout keeps running until that timeout destroys it. An effect without a master timeout is ended at once. Most callers use this way.
  - In the other way, every registered effect is ended at once. Two callers use this way.

So the effects that cannot end themselves last exactly as long as the appearance that played them. Effects with a master timeout may outlive their appearance, up to that timeout.

**When an appearance ends (observed).** After an ability's event runs its appearance steps, the client ends the appearance at once, unless the appearance is waiting on one of two things.

- If the appearance played a caster animation, the caster holds the appearance. The caster lets go in these cases:
  - The animation action finishes. The effects end in the usual way.
  - The caster starts another ability's animation. Every effect of the old appearance ends at once.
  - The ability's activation ends, for an ability with a cast or channel time. The effects end in the usual way when the ability succeeded, and at once when it failed or was interrupted. That the time checked is the cast or channel time is inferred.
  - Four other caster events end every effect at once. Which events these are was not found.
- If the appearance launched a projectile, it waits for the projectile. It ends 1 second after the projectile arrives. The effect that flies as the projectile does not wait. It is stopped when the projectile hits something or runs out of time. (Observed. That particles already in the air vanish with it is inferred.)
- Otherwise the appearance ends as soon as its steps have run. Effects without a master timeout end at once, and effects with one run on until it passes.

**Still not known.**

- Which four caster events end an appearance's effects at once. Interruption, death, stuns and knockbacks are likely, but this is inferred.
- What two special trigger kinds do, which end their appearance right after it runs.
- At the end, the client sweeps only the steps of the appearance that actually ran. This is inferred from how the steps are marked.
- Effects played by other callers, such as cutscenes, placeables and weapons, were not traced. That all 13,897 effects that cannot end themselves are played through appearances is inferred.
- Whether removing an effect really removes its live particles on the next frame. The removal was followed to the scene's removal step, and no wait for live particles was seen there. That step was not read to its end.

**Stopping an emitter (observed).** An emitter's `_fxHowToStop` field takes one of three values, `NORMAL`, `FADEOUT` or `HIDE`. The default is `NORMAL`.

- With `NORMAL` or `FADEOUT`, stopping the emitter pauses it. A paused emitter spawns no new particles, and its live particles live out their lifespans. The client treats `FADEOUT` the same way as `NORMAL` here.
- With `HIDE`, stopping the emitter also removes its particles at once.

**Appearances held by a lasting effect (observed, with one inference).** A lasting effect on a unit, such as a buff or a debuff, plays its `OnApply` appearance and holds it. When the effect object is reset, it lets the appearance go, and the appearance ends in the usual way. That the reset happens when the buff or debuff is removed is inferred. An `OnRemove` appearance ends as soon as its steps have run.

**Census of appearance ends.** OpenHero's `appearance_end_census` tool sorts all 20,655 appearance scripts by what they wait on. 1,565 wait on a caster animation and a projectile, 6,748 on a caster animation only, 682 on a projectile only, and 11,660 on neither. The scripts that wait on neither play 6,753 effects without a master timeout. 4,236 of those effects loop, and only 80 of them carry a `StopFX` handle. Most of these scripts are buffs, debuffs, loops, ticks, passives, stuns and shields, which the `OnApply` hold explains. Which of them are `OnApply` appearances, and which are not, was not counted. That needs the trigger each ability gives each script.

**Removing an effect (observed, with one inference).** When an effect is removed, each of its nodes hands its scene object to a removal list. The client empties that list once per frame and removes every object on it. So the live particles of a removed effect disappear on the next frame. This last step is inferred, because the scene's removal step was not read to its end.

**Nodes that stop themselves (observed).** The client was searched for every place that raises a node event.

- A transformer node stops itself when its transform finishes.
- A transform arc node and a model fader node raise their stop event when their arc or their fade finishes. They do not run their stop step, so only the listeners of that event react.
- A model node with `FadeOutOnFxStop` fades out when it stops. It does not stop itself.
- Emitter, model, light, projector, lightning, sound, 3D sound, follower, attacher and event nodes never stop themselves. They stop only through their stop triggers, or when the effect is removed.
- Group and master timeouts raise the timeout event, and fire rates raise the tick event, as described above.

The numbers of the transform and model fader events are inferred from the order of the client's trigger names. The start, stop, timeout and tick event numbers are observed.

### Unknown 6

This has not been researched in this pass. The existing simulation notes already cover part of it: child emitters are linked and spawned at death or on collision.

## Legacy effect code audit

This section lists every older effect code path that is still in place after the start-condition fix, what it does, what the game data and the client do instead, and what has to replace it. The binding targets come from `census/fx-startif-entries.txt`.

### L1. `ResolvedFx::apply_params` guesses what `@` keys do

In the client, a key that starts with `@` changes only the nodes whose `_fxStartIF` table lists that key, and only when the node's `_fxCheckDynData` flag is set. The table names the one field the key sets. Keys are case-sensitive. (Observed.) `apply_params` instead matches lower-cased key names against a hand-written list and changes every node of a kind. The arms are:

| Key or keys in `apply_params` | What `apply_params` does | Fields the game data binds the key to, with node counts |
| --- | --- | --- |
| `@fxStartDelay`, `@start_delay`, `@fxStartDelayLT`, `@fxStartDelayRT` | Adds the delay to the whole effect | `@fxStartDelay` sets `_fxStartDelay` on 721 nodes, on each node separately |
| `@audio` | Replaces the start and stop events of every sound, or adds a sound | `@audio` sets `_fxResourceName` of the sound nodes that list it (268) |
| `@AudioStartDelay` | Sets every sound's delay | `_fxStartDelay` (80) |
| `@Stop_Delay`, `@fxStopDelay`, `@fxDuration`, `@duration`, `@timeout`, `@fxTimeOut` | Sets the whole effect's timeout | `@Stop_Delay` sets `_fxStopDelay` (4). `@fxDuration` sets `_fxDuration` (69) or `_fxStartDelay` (26). `@fxTimeOut` sets `_fxTimeOut` (377, plus 183 under other spellings) |
| `@fxTintColor`, `@TintColor`, `@Color`, `@fxColor`, `@WeaponColor`, `@fxDiffuseColorFloor`, `@fxDiffuseColorWall` | Recolors every emitter, model, projector and lightning node, and accepts seven invented color names | `@Color` sets `_fxDiffuseColor` (189), `_fxTintColor` (43), `_fxProjectionColor` (42) or `_fxColor` (2), depending on the node. `@fxTintColor` sets `_fxTintColor` (109) or `_fxDiffuseColor` (50) |
| `@fxSpeed`, `@speed` | Sets the speed of every moving dummy | `_fxSpeed` (20) |
| `@fxAttachBone` and four other spellings | Overrides bones through `apply_bone_overrides` | `_fxAttachBone` (1,591), `_fxStartLocBone` (18) |
| `@fxAttachPosition` | Adds an offset to every node | Sets, not adds, `_fxAttachPosition` (831) |
| `@fxAttachRotation` | Adds a rotation to every node | Sets, not adds, `_fxAttachRotation` (335, plus 4 for `@FxAttachRotation`) |
| `@fxFireRate` | Sets the master fire rate | `_fxFireRate` (318) on the nodes that list it |
| `@trDuration`, `@_trDuration` | Sets every transformer and arc duration | `_trDuration` (347), `_fxStopDelay` (133), `_fxDuration` (71), `_fxTimeOut` (9), `_fxFireRate` (4) |
| `@ArcHeight` | Sets every arc's size | `_fxArcSize` (3) |
| `@fxTrailDecayModifier` | Multiplies trail decay and limits it to 0.05 to 1.5 | Sets `_fxTrailDecayModifier` (57) |
| `@fxParticleLifeSpanModifier` | Multiplies lifespans and limits them to 0.05 to 5 seconds | Sets `_fxParticleLifeSpanModifier` (64) |
| `@ThisValueX2EqualsTotalAngleValue` | Sets every projector's falloff angle | `_fxAttachRotation` (34) |
| `@fxScale`, `@scale` and three others | Multiplies the scale of models, emitters and projectors | `_fxScale` (1,588), `_trTargetScale` (5 plus 14 for `@Scale`), `_trStartScale` |

Bindings target 56 different fields in all. Replacing `apply_params` needs a field setter on each resolved node kind that applies the same parsing and unit conversion as the authored field.

### L2. `apply_implicit_bindings_full` changes fields directly

- For `ServerTravelTime` bound to a name containing `trduration`, it sets every transformer and arc duration, instead of the fields the nodes bind. It is the same guess as L1.
- The live travel time is limited to 0.08 to 2 seconds. The client has no such limit that we know of.
- A melee socket with no value falls back to `rightweapon`, and a ranged socket falls back to `fx_muzzle`. These are guesses.
- A ranged weapon's color is passed as an empty value, because OpenHero does not model blaster colors. (Inferred to match a weapon with no color crystal.) Three blaster bolt effects hold only one variant for each color, so they play no bolt with this value.

### L3. Sounds start on their own triggers (fixed)

The sound block in `step_fx_instances` used to start every sound of an effect on the first frame. It ignored each sound's `_fxWhenToStart`, `_fxStartFxName` and start delay, so the lightsaber effect played its deactivate sound when the blade turned on.

A sound now goes through the same event queue as every other node. It starts when its own trigger fires for the node named by `_fxStartFxName`, after its own `_fxStartDelay`, and its start conditions are checked first. When the effect ends or is cancelled, it stops only the sounds it actually started.

Counted over the 22,595 effect files: 19,000 sound entries in 9,174 files. 18,560 start on `ONFXSTART`, 131 on `ONFXSTOP`, 20 on `ONTARGETINGCOMPLETE`, 16 on `ONTARGETACHIEVED`, 2 on `ONFXTICK` and 2 on `ONFXTIMEOUT`. 271 say `NEVER` and are dropped when the file is read. 2,857 sounds start later than their trigger, and the longest delay is 120 seconds.

18,401 `_fxStartFxName` values name a node that exists in the same effect. The other 599, in 433 files, name no node, so those sounds never start. The client can only fire a trigger from a node that starts, so it has the same result.

A sound now also stops on its own stop trigger. When the event that `_fxWhenToStop` names fires for the node that `_fxStopFxName` names, the graph waits the sound's `_fxStopDelay` and then posts the sound's stop event. The client makes the same start and stop check for every node class, so a sound follows the same rule as any other node. A stop only ends a sound this effect has started, and it ends it once. A stop that arrives before the sound has started does nothing. A sound with no stop event is a one-shot sound, and it plays to its own end whatever its stop trigger says.

Counted again over the 22,595 effect files with `crates/cli/examples/sound_stop_census.rs`, 18,729 sounds can start. Of those, 14,030 stop on `ONFXSTOP`, 940 on `ONFXSTART`, 107 on `ONFXTIMEOUT`, 8 on `ONTARGETACHIEVED`, 2 on `ONTARGETINGCOMPLETE` and 2 on `ONFXTICK`. 3,640 say `NEVER`. No sound that can start leaves `_fxWhenToStop` empty. OpenHero still reads an empty value as `NEVER` for a sound, because the shared trigger reader would read it as `ONFXSTART` and end the sound as it begins.

Only 9,005 of these sounds have a stop event and a stop trigger, so only they can be cut short. Their stop triggers name these kinds of node:

| Stop trigger | Node kind | Sounds |
| --- | --- | --- |
| `ONFXSTOP` | The master node | 3,179 |
| `ONFXSTOP` | A group | 1,520 |
| `ONFXSTOP` | A model | 749 |
| `ONFXSTOP` | An emitter | 527 |
| `ONFXSTOP` | A projector, light or lightning node | 82 |
| `ONFXSTOP` | A transformer or transform arc | 61 |
| `ONFXSTOP` | A name that matches no node | 124 |
| `ONFXSTART` | A group | 683 |
| `ONFXSTART` | An emitter | 48 |
| `ONFXSTART` | The master node | 48 |
| `ONFXSTART` | A transformer or transform arc | 46 |
| `ONFXSTART` | A model | 14 |
| `ONFXSTART` | A projector, light or lightning node | 6 |
| `ONFXSTART` | A name that matches no node | 25 |
| `ONFXTIMEOUT` | A group | 25 |
| `ONFXTIMEOUT` | The master node | 9 |
| `ONTARGETACHIEVED` | An emitter | 6 |
| `ONTARGETINGCOMPLETE` | An emitter | 2 |

OpenHero still makes up how long models, emitters, projectors, lights and lightning nodes live (item G1). An emitter ends after one particle lifespan, and a model ends after a guessed 0.8 to 4 seconds. If those guessed ends stopped sounds, 1,358 looping sounds would be cut short. A sound therefore ignores a stop, timeout or expiry event that a guessed lifetime raised. It still stops on events from groups, the master node, transformers, transform arcs and stop triggers. This guard should be removed when item G1 is fixed.

### L4. `build_debris_picks` picks one random model

When four or more models in one group share an attach node, it plays one of them at random. Nothing in the client is known to do this. In the game data, such alternatives are chosen by `_fxStartIF` conditions or by script rolls (S5).

### L5. Made-up durations and limits

These are gaps G1 to G4 and R1 to R13 above. The 335 lines are listed in `census/fx-code-limits.txt`.

### L6. Weapon color textures

`classify_weapon_color` picks the nearest of seven colors for the lightsaber blade, to choose the particle file's `WeaponColor_<Color>` textures. The particle files do name these textures, but the client's rule for choosing one has not been checked yet.

### L7. The armory's own sound path (fixed)

An ability cast used to play each effect's sounds twice. The effect graph started them on their triggers, and `swtor_world::sfx::effect_sounds` read the same sound list and handed the events to the armory, which played them again at the cast.

The rule now matches the one the effect graph makes. The graph builds every effect whose name does not start with `audio_`, because `fx::resolve_with_params` refuses those names. An effect it builds starts its own sounds, and an `@audio` parameter on such a file is bound to the sound node that lists it, so the graph starts that event too. Only a sound dummy keeps its event with the caller. `sfx::is_sound_dummy` names the test, and `sfx::effect_sounds` and `sfx::sound_dummy_events` return a dummy's event and nothing for any other effect.

The four places that started an effect's sounds by hand follow the rule:

- `crates/openhero/src/armory.rs` (`ability_sounds`) starts only a dummy's event at a cast or a hit.
- `crates/viewer_talk/src/lib.rs` starts a cutscene `Play VFX` effect's sound list only when the effect does not resolve, because then nothing else will start it.
- `crates/viewer_talk/src/lib.rs` starts an appearance script's effect sounds only when that effect was not drawn.
- `crates/openhero/src/ccs.rs` already played only `audio_` dummies, and now uses the shared test.

`crates/cli/src/main.rs` (`tor sounds`) lists every event an effect can play, whoever starts it, through the new `sfx::all_effect_events`.

## Recommended order of work

1. Research the six unknowns above.
2. Parse `_fxStartIF` as a table on every node type. Apply its conditions, and bind dynamic data to the named fields. Remove `apply_params` name guessing and the whole-effect recolor.
   - Done for conditions. Every node type now reads its `_fxStartIF` table and its `_fxCheckDynData` flag. The condition values an effect is played with are stored once per effect, with the first value for a key kept. A node starts only when its conditions match exactly. The old expression evaluator is removed. `crates/cli/examples/fx_gate_trace.rs` prints which nodes start for a given set of values.
   - Still to do: bindings are parsed but not yet applied, so `apply_params` still guesses field names and still recolors the whole effect.
3. Run the appearance script live for every cast with `EppRuntimeInstance`, fed by real animation notes, projectile events and combat results. Remove the hand-written ability and script rules from `armory.rs`.
4. End nodes through their stop triggers, and remove the made-up durations.
5. Parse two-stage curves and ranges inside keyframes, draw ranges for each particle, and keep curves animated through to the runtime. Remove the made-up limits that the client does not have.
6. Trace 3 to 5 real abilities through the running engine, and compare spawn times, positions, colors and node counts with the authored data.

## Projectors on characters

This was found on 29 December 2026 by reading the code, and it is not fixed. A flat projector that paints a character is either not drawn or smeared over the whole body, so SWTOR's lightsaber slash marks do not appear correctly. [`LIGHTSABER-SLASH-MARKS.md`](LIGHTSABER-SLASH-MARKS.md) has the cases and a proposed change.

## Appendix A. Every `_fxStartIF` entry

The complete list is in `census/fx-startif-entries.txt`. It has 929 distinct entries, 567 bindings and 362 conditions, with the number of nodes that use each one.

## Appendix B. Every limit in the FX code

The complete list is in `census/fx-code-limits.txt`. It has all 335 lines in `swtor_world/src/fx.rs`, `viewer_bodies/src/fx/` and `viewer_bodies/src/fx_eval.rs` that call `clamp`, or set a floor or a ceiling with `max` or `min`.

## Appendix C. Value formats in particle files

The complete table of value formats for every particle property is in `census/fx-prt-value-formats.txt`, with an example of each uncommon format.

## Appendix D. How to repeat the scan

1. Build and run `crates/cli/examples/fx_dump.rs`. It writes every particle file and effect spec file in the install to a folder, named by archive hash.
2. Sort the particle values by format with a small script over that folder, as the table in Appendix C shows.
3. Collect every `_fxStartIF` table with `grep -rho "<f name='_fxStartIF'>\(<k>[^<]*</k><e>[^<]*</e>\)\+</f>"` over the effect spec folder.
