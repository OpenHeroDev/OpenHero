# FX Parity Handoff

> This is a record of 2026-12-09 with an update of 2026-12-21, not the current state. The binding rewrite and the sound trigger work are finished. The other items were not checked again. The module it calls `swtor_world::fx` is now `swtor_combat_data::fx`. See [FX-SCRIPT-RUNNER-PLAN.md](FX-SCRIPT-RUNNER-PLAN.md) for what remains.

Written on 2026-12-09 at the end of a session. This document records where the effort to bring OpenHero's effects in line with SWTOR's stands, what was learned, and how to resume. The full audit is in `FX-PARITY-AUDIT.md`. The raw client findings, with addresses, are kept outside this repository in `swtor-binary-notes/FX-STARTIF-AND-HUE-BINARY-REFERENCE.md`.

## Goal

The user wants OpenHero's effects and combat effects to match SWTOR's. Many effects did not display correctly. The user works on `main` without a worktree, and checks visual results personally.

## Commits from this session

| Commit | What it holds |
| --- | --- |
| `cbbcd28` | The full effect pipeline audit and the census files |
| `2e3c58d` | Research results on start conditions, condition sources and hue, plus two census tools |
| `608197c` | The weapon script condition values, read from the decompiled script |
| `19091ab` | Effect start conditions: every node reads its `_fxStartIF` table and `_fxCheckDynData` flag, and starts only when its conditions match |
| `94bb687` | Weapon color condition values, and play-time bindings applied before sounds start |
| `393e0c7`, `873111b` | The legacy effect code audit |
| `173cf31` | The binding rewrite, described below |
| `ba84226` | Each sound starts on its own trigger, node and delay |
| `99295f4` | Each effect's sounds play once: the graph starts them, and the caller starts only a sound dummy's event |
| `d684b2c` | Cutscene script effects receive the values their script passes, so an `@audio` sound on such an effect plays again |
| `f41344f` | Each sound stops on its own stop trigger, node and delay |

## What was learned

### Start conditions and bindings (observed in the client)

- Each effect node can carry a `_fxStartIF` table of key and value pairs.
- The caller passes key and value pairs when an effect plays. A key that starts with `@` is a binding. Every other key is a condition value, stored once for the whole effect. The first value given for a key is kept.
- When a node's start trigger fires, every one of its conditions must have a stored value that matches exactly, letter case included. A missing key or a different value stops the node from starting. An empty condition value matches only an empty passed value. Nothing skips empty entries.
- Conditions are checked only when the node's `_fxCheckDynData` flag is true. (Inferred from data: 9,707 condition nodes set it true and 168 false.)
- A binding is applied only on nodes whose table lists the key, and only when their `_fxCheckDynData` flag is set. The table names the one field the key sets. Keys are case-sensitive, because the client hashes them without folding case.
- Bindings target 56 different fields. The complete list with node counts is in the audit's section L1.

### Where condition values come from

- A client script sets `ON`, `OFF`, `TRAILS` and `WEAPONHAND` on each equipped weapon's effect when the weapon turns on or off, and plays the effect again with `FIRE=TRUE` when it fires. The exact values are in the audit.
- Appearance scripts pass other condition keys, such as `ATTACKSIDE`, `FXTRAILRT`, `ITEM` and `POWER`.
- `WEAPONCOLOR` and `CRITSWING` are condition keys filled from weapon data during play. Effects test `WEAPONCOLOR` for `RED`, `ORANGE`, `PURPLE`, `BLUE`, `GREEN`, `YELLOW`, `WHITE`, or an empty value.
- 27 standard blaster bolt effects test for an empty `WEAPONCOLOR`. Three have one variant for each color and no empty variant. Which value the game passes for those weapons is unknown.

### Hue

- The game has 172 named hues in `/resources/server/tbl/fxhuecolors.tbl`. Each is a color gradient.
- The request that plays an effect can carry one hue name, and the whole effect shares it. Model nodes and particle systems that use hue both receive it.
- How a gradient becomes the four particle hue shader colors has not been traced.

### Particle size (observed)

- Size is `Size2D`, evaluated at the particle's age over its lifespan. A missing `Size2D` gives 0.01. Values below 0.00001 become 0, and values above 1000 become 1.
- `XScale2D` and `YScale2D` stretch the two quad axes, but only when both are set.
- `ResizeEachUpdate` and `ScaleEachUpdate` decide whether these are evaluated every frame or once at birth. Both default to every frame.

### Node lifetime and effect end (observed, 2026-12-10)

The full results are in the audit, under "Unknown 5. Node lifetime and effect end".

- A group's `_fxTimerType` controls only its fire-rate timer. An `ONESHOT` group stops itself after its `_fxFireRate` period. A `TICKER` group raises a tick event every period. A `NEVERFIRE` group has no fire-rate timer.
- A group's `_fxTimeOut` raises the group's timeout event and does nothing else. The group does not stop unless one of its stop triggers listens for that event.
- A stopping group raises its stop event but does not stop its children. Each child stops through its own stop trigger.
- The master node's timeout destroys the whole effect. When the master node stops, the effect is destroyed 5 seconds later, unless its authored timeout is still pending.
- 13,897 effects cannot end themselves. The caller ends them. Every effect an appearance script plays is registered with that appearance. `StopFX` ends an effect at once. When the appearance ends, effects without a master timeout are ended at once, and effects with one run on until it passes.

### Still not researched

- Which four caster events end an appearance's effects at once. The rest of the appearance end rule is in the audit.
- Whether particles already alive keep drawing after their effect is removed.
- Effects played outside appearance scripts, such as by cutscenes, placeables and weapons.
- Whether an emitter, model, projector, light or lightning node ever stops itself.
- Unknown 6: child emitter behavior (`EmitSpec`, `EmitAtDeathSpec`, `EmitFXSpec`, `LinkChildren`, `ChildrenInheritMomentum`).
- Part of both is already in the private simulation notes.

## The binding rewrite (finished)

`fmt_swtor::fxspec::apply_bindings` writes each `@` value into the field text of the nodes that list the key, before parsing. `swtor_world::fx::resolve_with_params` passes the values through it, then stores the condition values. The armory resolves every ability effect through it, and the gate tool does too.

`ResolvedFx::apply_runtime_binding` sets the fields that only arrive during play, such as the `epp` implicit bindings. Each node's own `StartGate` decides whether it takes a value, so a key reaches only the nodes that list it. The resolved transformer now keeps `_fxStartDelay` and `_trDelay` apart, and the emitter keeps the particle lifespan before its modifier, so a play-time value can replace either one without being applied twice.

The guessed `@` arms in `apply_params` are gone, with the effect-wide start delay and timeout they set. So is the travel-time arm in `apply_implicit_bindings_full`, which set every transformer and arc duration, and the 0.08 to 2 second limit on live travel time in the effect graph.

### Which nodes the travel-time keys reach

Counted over all 22,595 effect files, on nodes whose `_fxCheckDynData` flag is true. The keys come from the `epp` scripts; the census tool `epp_params_census` shows that every dynamic binding the scripts declare is one of these six keys.

| Key | Field | Node list | Nodes |
| --- | --- | --- | --- |
| `@fxStartDelay` | `_fxStartDelay` | `_fxList` | 450 |
| `@fxStartDelay` | `_fxStartDelay` | `_fxEmitterList` | 187 |
| `@fxStartDelay` | `_fxStartDelay` | `_fxTransformerList` | 16 |
| `@fxStartDelay` | `_fxStartDelay` | `_fxModelList` | 8 |
| `@fxStartDelay` | `_fxStartDelay` | `_fxProjectorList` | 2 |
| `@trDuration`, `@_trDuration` | `_trDuration` | `_fxTransformerList` | 345 |
| `@trDuration` | `_fxDuration` | `_fxTransformArcList` | 68 |
| `@fxDuration` | `_fxDuration` | `_fxTransformArcList` | 69 |
| `@fxDuration` | `_fxStartDelay` | `_fxEmitterList` | 26 |
| `@trDuration` | `_fxStopDelay` | `_fxEmitterList` | 53 |
| `@trDuration` | `_fxStopDelay` | `_fxModelList` | 40 |
| `@trDuration` | `_fxStopDelay` | `_fxList` | 6 |
| `@fxFireRate`, `@trDuration` | `_fxFireRate` | `_fxList` | 284 |
| `@trDuration` | `_fxTimeOut` | `_fxList` | 6 |
| `@ParticleLifeSpanModifier` | `_fxParticleLifeSpanModifier` | `_fxEmitterList` | 42 |

Seven further entries list an empty field name, which binds nothing.

The audit counts more entries per key because it counts every node, including the ones whose `_fxCheckDynData` flag is false and the master group, which the parser does not read a table for. A master group's `_fxControlScript` is the one bound field outside these lists, and the runtime setter writes it to the effect's control script.

### Traced effects

`fx_gate_trace` was run on five real effects an ability plays: `abilities/all/all_dynamic_saber_crit_trail_01`, `abilities/all/all_dynamic_saber_crit_trail_fade_01`, `abilities/sith_inquisitor/si_lightningdrain_bodyarcs`, `abilities/blasterfire/dynamic_standard_blaster_bolt` and `abilities/trooper/tr_full_auto_dynamic_muzzle_flash`.

- The two saber trail effects start their `Trail` group and their emitter. The group lists `@fxStartDelay` and `@fxFireRate`, and the emitter lists `@fxTrailDecayModifier` and `@fxParticleLifeSpanModifier`.
- The lightning drain effect's sound node lists `@audio`, and its resource name is the event the ability passes.
- The standard blaster bolt skips its `bolt` group when `WEAPONCOLOR=BLUE`, because that group tests for an empty value.

### What is left in the binding work

- The weapon color handler still recolors every emitter and model (audit item B4), and the lightsaber texture choice is still a guess (item L6).
- `apply_bindings` reads node tables only inside the node lists. A master group's own table is not read.

## The sound triggers (finished)

A sound is now a node of the effect graph like any other. It starts when its own `_fxWhenToStart` fires for the node its `_fxStartFxName` names, waits its own `_fxStartDelay`, and checks its own start conditions first. The graph keeps the index of every sound it actually started, and the effect's end or cancellation stops those sounds and no others. Before this, the sound block started every sound of an effect on its first frame and ignored the triggers, so the lightsaber effect played its deactivate sound when the blade turned on.

Counted over the 22,595 effect files, there are 19,000 sound entries in 9,174 files.

| `_fxWhenToStart` | Sounds |
| --- | --- |
| `ONFXSTART` | 18,560 |
| `ONFXSTOP` | 131 |
| `ONTARGETINGCOMPLETE` | 20 |
| `ONTARGETACHIEVED` | 16 |
| `ONFXTICK` | 2 |
| `ONFXTIMEOUT` | 2 |
| `NEVER` | 271 (dropped when the file is read) |

2,857 sounds start later than their trigger, and the longest delay is 120 seconds. 18,401 `_fxStartFxName` values name a node in the same effect. The other 599, in 433 files, name no node, so those sounds never start; the client can only fire a trigger from a node that starts, so it has the same result.

Sound stop triggers are now implemented too. They are described in the section below.

The sound nodes' own tables also carry play-time bindings: 2,418 sound nodes read dynamic data, and their tables test `WEAPONHAND` (1,078 for `RIGHT`, 1,044 for `LEFT`) or bind `@audio`, `@audiostartdelay`, `@audiostopdelay` and `@fxVolume`. The `@audio` keys are written into `_fxResourceName` before parsing, so they already worked; the rest reach the fields their tables name.

Traced with `fx_gate_trace`:

- `abilities/jedi_consular/jc_forceslam_debris_cast_01`: three sounds on `m_RockChunk`, `g_Wake` and `e_ChunkMetalDebris`. The first starts 0.60 seconds after its trigger.
- `abilities/spy/sp_explosiveprobe_target`: four sounds, each waiting on `g_FlyOut Trail` or `g_FlyIn Trail`.
- `abilities/sith_inquisitor/si_lightningdrain_bodyarcs`: one sound on `NewFxGroup`, still through its `@audio` binding.
- The five effects traced for the binding rewrite (`all_dynamic_saber_crit_trail_01`, `all_dynamic_saber_crit_trail_fade_01`, `si_lightningdrain_bodyarcs`, `dynamic_standard_blaster_bolt`, `tr_full_auto_dynamic_muzzle_flash`) keep their node counts.

The tool now prints a line for every sound with its trigger, source node and delay.

## The sound stop triggers (finished)

A sound now also stops on its own stop trigger. When the event that `_fxWhenToStop` names fires for the node that `_fxStopFxName` names, the graph waits the sound's `_fxStopDelay` and then posts the sound's stop event. The client makes the same start and stop check for every node class, so a sound follows the same rule as any other node. A stop only ends a sound this effect has started, and it ends it once. A stop that arrives before the sound has started does nothing. A sound with no stop event is a one-shot sound, and it plays to its own end whatever its stop trigger says.

Counted again over the 22,595 effect files with the new census tool `sound_stop_census`, 18,729 sounds can start. Of those, 14,030 stop on `ONFXSTOP`, 940 on `ONFXSTART`, 107 on `ONFXTIMEOUT`, 8 on `ONTARGETACHIEVED`, 2 on `ONTARGETINGCOMPLETE` and 2 on `ONFXTICK`. 3,640 say `NEVER`. No sound that can start leaves `_fxWhenToStop` empty. OpenHero still reads an empty value as `NEVER` for a sound, because the shared trigger reader would read it as `ONFXSTART` and end the sound as it begins.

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

### Traced effects

`fx_gate_trace` now prints each sound's start and stop events and its stop trigger, source node and delay. It was run on four real effects that have looping sounds:

- `sfx_ability_general_probe1_hoverloop` and `sfx_ability_general_probe1_chatterloop`, in a spy probe effect, start when `probe - fly in` starts. They stop when `probe - fly out` starts. The probe's fly-in and fly-away sounds have no stop event, so they play to their end.
- The three missile trail loops of the bounty hunter's heat-seeking missiles each stop when their own missile group (`Left`, `Mid` or `Right`) stops.
- In a lightsaber weapon effect, `sfx_weapon_tyth_fire` and the two active hum loops stop when `lightsaber_loop` stops. The activate and deactivate sounds have no stop event. The hand-specific sounds start only when `WEAPONHAND` matches.
- `sfx_ability_sithinquisitor_shock_aftershock` and `sfx_ability_iokathdroid_telemetry_transfer_loop` stop when the `NewFxGroup` group times out.

These traces use the engine's own resolver. The live graph run was not traced here, because the user checks the running build personally.

### Inferences to confirm

- A stop that arrives before its sound has started does nothing, and the sound then starts and plays until a later stop or the end of the effect. The client's stop routine on a node that has not started was not read.
- When a start and a stop fall on the same frame, the start runs first. This follows the order of the client's shared check, which tests the start trigger and then the stop trigger. 44 sounds, such as an armor flourish loop, start and stop on the same event with no delay. They are cut off at once, as the data says.
- A sound's stop posts its stop event with the sound's fade-out length. What the client's stop routine does for a sound node was not read.

## The duplicate sound path (finished)

An ability's effects used to play each of their sounds twice. The graph started a sound on its trigger, and the armory also played the event it read from the same effect file at the cast. Cutscene script effects had the same double.

The rule is now the one the graph itself makes. `fx::resolve_with_params` refuses every effect name that starts with `audio_`, so the graph builds every other effect. An effect it builds starts its own sounds, and an `@audio` parameter on such a file is bound to the sound node that lists it, so the graph starts that event too. That leaves the sound dummies: `swtor_world::sfx::is_sound_dummy` names the test, and `sfx::effect_sounds` and `sfx::sound_dummy_events` return a dummy's event and nothing for any other effect.

The four call sites follow that rule. `armory::ability_sounds` starts a dummy's event at a cast or a hit. The two cutscene sites in `viewer_talk` start an effect's sound list only when the effect was not drawn. The character creator already played only dummies and now uses the shared test. `tor sounds` still lists everything an effect can play, through the new `sfx::all_effect_events`, because it is a tool for reading an effect rather than for playing it.

A sound the graph starts is read on its first use, as before: `play_fx_sounds` decodes an event that is not yet in `AbilitySounds::by_event` on a worker and plays it when it arrives. Ability casts therefore no longer preload the effect-file events at kit load, and the viewer's line `sounds: N abilities have sounds, M sound files read` now counts the dummy events and the built-in combat events.

## 2026-12-21 update on `main`

The remaining FX-parity and G1 cleanup items were completed on `main` without creating a worktree.

### Removed and replaced paths

- `swtor_world::fx` removes the dead midpoint-sampled and clamped `ResolvedEmitter` fields (`lifespan`, `lifespan_unmodified`, `buoyancy`, `drag`, `attractor_strength`, `emitter_radius`, `shell_thickness`, `spray_angle`, `light_multiplier`, `normal_curvature`, `u_pivot_offset`, `v_pivot_offset`, `trail_decay`, `trail_add_rate`, `alpha_falloff`, `far_alpha_falloff`, and `random_start_frame`).
- `FxModelBatches` (`fx_batches.rs`) and the dead particle and trail functions in `fx_eval.rs` (`step_particle_motion`, `eval_billboard_rotation`, `eval_distance_scale_adjustment`, `eval_distance_rate_adjustment`, `eval_billboard_scale`, and `eval_trail_sample_color`) are removed.
- `eval_light_params` (`fx_eval.rs`) removes its `40.0` m range cap, and lightning linked lights (`lightning.rs`) remove their `0.5` to `40.0` m range clamp. Both keep only a `0.01` m positive minimum.
- `EmitFXSpec` nested effects (`particle_sim.rs`) run with `f32::INFINITY` until the parent particle dies, and `DoChildEmitter` despawns its anchor node when the child emitter finishes. The `0.5` to `4.0` second and `1.5` second lifetime clamps and the `0.08` to `2.0` second and `0.033` to `1.5` second emitter interval clamps are gone.
- `resolve_projectile_fallback` (`swtor_world::fx`) removes its `10.0` to `60.0` m/s speed clamp, `0.3` to `4.0` m arc clamp, `0.15` to `1.2` second duration clamp, and `1.5` second master timeout.
- Projector `_fxFalloffAngleStart` and `_fxFalloffAngleStop` fields now parse and carry `Curve<f32>` on both layers and sample per frame in `FxProjectorFresnel`.
- `ModelsInFxOnly` projectors gather all `_fxModelList` nodes in the effect symmetrically regardless of start order, track live `world_to_proj` transforms per frame, carry live `Transform` controllers, fade on `StopGroup`, and match the client's layer-1 angle normal and inverse-transpose scale normal math.
- Saber `fx_saber` attachment orientation removes the `-Vec3::Y` flip and aligns `+Vec3::Y` along the blade, and billboard quad placement in `particle_sim.rs` subtracts `UPivotOffset` and `VPivotOffset` (`center + rw * (cx - pu) + uh * (cy - pv)`).
- `AlphaRefUsesEmitterLifeSpan` samples `AlphaTestReference` over the emitter's `LifeSpan` evaluated at `(0, 0, 0)` instead of `1.0` or the emitter group timeout.
- Creature `Role::Attack` animation fallback is restored in `viewer_bodies::driven`, lightning `_fxUseHue` and `multi_target_mode` (`Chained`, `Sequence`, and `Spread`) are wired, and ranged implicit bindings (`PrimaryRangedData`, `SecondaryRangedData`) receive weapon crystal color.
- Aura range-gated look holds (`guard_looks` and `end_look_hold`) are scoped to look appearances so crossing a guard range boundary does not cancel unrelated buff holds or emit empty stops.
- 2D FX sound fades (`ScaledAudio` and `FxSoundFade`) preserve `scaled_initial_vol` without double-scaling volume.

### Remaining legacy paths on `main`

- L1 and L2 are replaced by the binding rewrite, and `PrimaryRangedData` and `SecondaryRangedData` now forward weapon crystal color. The remaining fallback in L2 is melee and ranged socket fallback to `Bip01` when weapon attachments are absent.
- L3 is done, and the `guessed_ends` sound guard is removed.
- L4 (`build_debris_picks`) and L5 (made-up node durations and limits) are removed.
- L6 (`SpecifyTexturePerWeaponColor` and `SpecifyTrailTexturePerWeaponColor`) uses the particle file's per-color texture tables.
- L7 is done. An effect the graph builds starts its own sounds, and only a sound dummy (`audio_…`) keeps its event with the caller.
- S1 to S8 are replaced by the live appearance script runner (`FX-SCRIPT-RUNNER-PLAN.md`).
- `FxTimedMesh` (`spawn_nodes.rs`, `projectors_lights.rs`, and `step.rs`) still drives `_fxModelList` nodes and ground or attached-volume projectors for transform, fade, and material animation.
- A ground projector follows its node. `projector_follow.rs` moves the box in the material with the node, and it cuts the area's surfaces again when the box leaves the ones it has. Moving platforms are still not painted, because the surface cut leaves them out.
- Ground projectors still build an 8x8 terrain-draped mesh (`build_terrain_projector_mesh`), and attached non-`ModelsInFxOnly` CUBE volume projectors still draw an inward box mesh (`volume`), because OpenHero does not yet run full screen-space deferred decal projection against arbitrary scene geometry.
- Ground or attached-volume projectors with animated transforms on `_layer1` still spawn a second mesh entity (`ent1`) rather than compositing two animated projector transforms in one pass.
- `fx_light_lumens` (`fx_eval.rs`) still scales FX light intensity by `Lighting::lamp_lumens` and `OPENHERO_LAMP_LIGHT` pending in-game brightness confirmation.
- Particle trail materials (`particle_sim.rs` and `particle_trail.rs`) still force `(D3DBLEND_SRCALPHA, D3DBLEND_ONE)` (`(5, 2)`) because the client's trail material was not read.
- `resolve_projectile_fallback` (`swtor_world::fx`) still guards arc duration with `(12.0 / speed_m).max(0.05)` and substitutes `10.0` m/s when `speed <= 0.0` to prevent zero-speed division when no `.fxspec` file is named.
- `swtor_world::fx` still floors projector `u_tile` and `v_tile` at `0.01` so non-positive authored tile rates (such as `-1.0`) do not invert or collapse shader UVs.

## Tools

- `crates/cli/examples/fx_dump.rs` writes every effect and particle file to a folder.
- `crates/cli/examples/epp_params_census.rs` lists every key that appearance scripts pass.
- `crates/cli/examples/scpt_strings.rs` searches compiled client scripts.
- `crates/cli/examples/node_stop_census.rs` counts the stop triggers of every node kind, and every group's timer type and timeout.
- `crates/cli/examples/sound_stop_census.rs` counts how the sounds in a folder of effect files stop, and which kind of node each stop trigger names.
- `crates/cli/examples/fx_gate_trace.rs` resolves an effect by name, or from a loose file, and shows which nodes start for given values.
- The emulator's script decompiler is built in the scratch folder. Run it on a folder that holds only `swtor_main_global_1.tor`, with a `0x` script id. The decompiled weapon scripts are in the scratch folder `weapon_scripts`.

## Run notes

- Run archive-reading tools under `systemd-run --user --scope -p MemoryMax=4G`. An address-space limit (`ulimit -v`) breaks the archive memory maps, and reads then fail without a clear error.
- `character_shader_tests` in `openhero` now passes (`main_pass_viewport` added to the test `View` stub).
- `scripts/__pycache__/` is untracked and is not part of this work.

## Recommended prompt to resume

> Continue the OpenHero FX parity work on `main`. Read `docs/FX-PARITY-HANDOFF.md` and `docs/FX-PARITY-AUDIT.md` first. Unknown 5 is researched. Plan the change for item G1. Nodes end only through their stop triggers. Groups follow their timer types. The master timeout destroys the effect, and a stopped master is destroyed 5 seconds later. An appearance ends its effects by the rule in the audit: after its steps run, after its caster animation finishes, or 1 second after its projectile arrives. Then replace the made-up node lifetimes (audit items G1 and L5) with the client's rule, and remove the guard that stops guessed lifetimes from ending sounds. Trace 3 to 5 real abilities with `fx_gate_trace`, build with `scripts/viewer-quick.sh`, and let me check the result in OpenHero before committing.
