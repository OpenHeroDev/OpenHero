# Combat Visual Effects Parity Audit and Fix Record

> This is a record of 2026-12-14 with an addendum of 2026-12-21, not the current state. The effect runtime it places in `viewer_bodies` is now in `viewer_fx`. Source paths were updated after crates were split. Line numbers are from the review date. See [FX-SCRIPT-RUNNER-PLAN.md](FX-SCRIPT-RUNNER-PLAN.md) and [SWTOR-LIGHTING-PARITY-GAPS.md](SWTOR-LIGHTING-PARITY-GAPS.md) for what remains.

This audit documents every combat visual effects subsystem, effect specification node type, particle property, dependent rendering shader, Fresnel formula, and body or world attachment mechanism in OpenHero as of 2026-12-14. It compares OpenHero against observable Star Wars: The Old Republic file formats, shader parameter contracts, and client runtime behavior on branch `fix/combat-fx-parity` in the `OpenHero-fx-audit` worktree.

All descriptions in this document are clean-room functional and mathematical specifications. Zero binary addresses, file offsets, virtual table layouts, executable metadata, C++ symbol names, disassembly, or client binary strings appear anywhere in this file.

## Scope and Test Status

Four implementation milestones (`M1` through `M4`) updated the parsers in `fmt_swtor`, the effect and material resolvers in `swtor_world`, the shader extensions in `viewer`, and the runtime spawning, simulation, attachment, projector, particle, lightning, blaster, and oracle systems in `viewer_bodies`. The incremental workspace build completed in 8.17 seconds via `./scripts/viewer-quick.sh`, and the `viewer_bodies` release test suite passed all 61 tests with zero failures.

At the user's request on 2026-12-14, headless end-to-end combat traces across live `.tor` archives (`fx_combat_e2e_traces.rs`) and parallel code and specification reviews were tabled so the user can test the updated build directly in-game. Live visual inspection was not performed by the team in accordance with project boundaries.

## Combat Visual Effects Pipeline Subsystems

The combat visual effects pipeline transforms an ability activation into live scene geometry, particles, lights, projectors, decals, lightning ribbons, and audio events through seven sequential subsystems.

### Ability and Effect Appearance Script Triggers

Ability records list one or more effect appearance scripts (`epp.*`) for casts, channels, hits, and lasting effect applications. Each appearance script stores an ordered list of steps, eight trigger maps, per-step conditions, and action commands.

OpenHero implements all 8 trigger maps, which cover `STEPS`, one-shot caster animation note triggers, repeatable caster animation note triggers, target animation note triggers, guaranteed fallback steps, projectile collision triggers, projectile proximity triggers, projectile timeout triggers, and appearance-end steps. OpenHero implements all 43 step conditions (`effAppCondition_*`), `Else` chaining across sibling steps, `Roll` weighted draws, `SetVar` variable assignment, `IncrementSharedVar` shared counter updates, `SetHitNote` immediate note dispatch, `GetNextResult` and `SkipNextResult` multi-hit traversal, `ReplayAppearance` looping, `PlaySound` audio cues, and `StopFX` handle cancellation.

Before this parity pass, `PlayFX` and `PlayProjectile` commands only read lightsaber color from melee slots and passed an empty weapon color for ranged weapons (`PrimaryRangedData` and `SecondaryRangedData`). The `M2` update in `swtor_world/src/appearance_script.rs` added `resolve_play_fx_hue`, `resolve_play_fx_params`, and `play_fx_hue_curve`. Those helpers resolve explicit parameter overrides (`fxHueOverride`, `dynFxHueOverride`, `fxHueColor`, `HueColor`, `WEAPONCOLOR`), expanded script variables from `SetVar` and `Roll`, implicit weapon crystal bindings (`PrimaryMeleeData`, `SecondaryMeleeData`, `PrimaryRangedData`, `SecondaryRangedData`), and `Context.fx_hue_override` into named hues from `/resources/server/tbl/fxhuecolors.tbl`.

### Actor Roles

Appearance scripts bind `PlayFX` and `PlayProjectile` commands to 19 actor role identifiers (`effAppActor_*` 1 through 19).

1. `Invalid` (1) leaves the actor unset.
2. `Global` (2) targets all players in the global audience.
3. `Caster` (3) targets the ability caster character root node.
4. `Target` (4) targets the ability target character root node.
5. `World` (5) targets the fixed world origin.
6. `GroundTarget` (6) targets a ground-targeted area coordinate or the target's feet.
7. `PreviousTarget` (7) targets the prior target in a chained effect.
8. `Caster_PrimaryMelee` (8) targets the caster's main-hand melee weapon node.
9. `Caster_SecondaryMelee` (9) targets the caster's off-hand melee weapon node.
10. `Caster_PrimaryRanged` (10) targets the caster's main-hand ranged weapon node.
11. `Caster_SecondaryRanged` (11) targets the caster's off-hand ranged weapon node.
12. `Target_PrimaryMelee` (12) targets the target's main-hand melee weapon node.
13. `Target_SecondaryMelee` (13) targets the target's off-hand melee weapon node.
14. `Target_PrimaryRanged` (14) targets the target's main-hand ranged weapon node.
15. `Target_SecondaryRanged` (15) targets the target's off-hand ranged weapon node.
16. `Projectile` (16) targets the active projectile entity.
17. `CasterOffset` (17) targets an offset relative to the caster.
18. `StraightShot` (18) targets a straight forward ray from the caster.
19. `None` (19) assigns no actor.

Before this pass, `viewer_bodies/src/fx/place.rs` only checked a single `muzzle` field on `SkinnedBody` and could not locate off-hand ranged muzzles, lightsaber blade hooks (`fx_saber`, `fx_saber_02`, `fx_clash`), or target weapon attachments. In `M4`, `OutfitPart` and `SkinnedBody` now retain tracked `weapon_attachments` across `weapon_homes` stow transitions, and `bone_on` resolves weapon attachments case-insensitively before falling back to `Bip01` across both mainhand and offhand melee and ranged roles.

### Appearance Hold Lifetimes

`FxAppearances` tracks each live appearance script run and manages effect cleanup when the script completes. Scripts that play a caster animation hold their effects until the animation completes or is superseded by another ability animation. Scripts that launch a projectile hold their effects until 1.0 second after projectile arrival. Lasting `OnApply` buff and debuff scripts hold their effects until the combat state removes the lasting effect. Interrupted casts, deaths, stuns, and knockdowns terminate active appearance holds immediately (`at_once`), while normal appearance completion preserves effects that own an explicit master timeout until that timeout expires.

### Projectile Transaction Oracle

`ProjectileOracle` tracks in-flight `PlayProjectile` transactions and emits `OnProjectileNear`, `OnProjectileCollide`, and `OnProjectileTimeout` triggers back to the waiting appearance script.

Previously, `ProjectileOracle::register` clamped `timeout_secs` to `[0.1, 15.0]` seconds and `speed_m` to a minimum of `1.0` metres per second, while callers in `place.rs` and `blaster.rs` substituted a hardcoded `4.0` second timeout. In `M4`, those arbitrary clamps and the `4.0` second fallback were deleted, and `register_client_projectile` enforces client timing rules so non-constant-time projectiles satisfy `distance <= speed * 5.0` with a 5.0-second maximum flight window while constant-time projectiles expire at `now + time + 1.0` seconds.

### FX Relevance and Proportional-Derivative Budget

`FxRelevanceBudget` bounds frame cost during dense combat using a proportional-derivative controller configured across five quality tiers (`0` through `4`). Tier `0` is unlimited. Tiers `1` and `2` target 5 effects with a 50 m falloff and a 0.10 maximum threshold. Tier `3` is the default and targets 10 effects with a 70 m falloff and a 0.05 maximum threshold. Tier `4` targets 25 effects with a 100 m falloff and a 0.02 maximum threshold. The controller clamps active effect limits to `[5, 50]`, updates the culling threshold using gains `kp = 0.025` and `kd = 0.01`, and scores each effect by `max(angular_coverage, 1.0 - distance / max_distance)`. This subsystem matches the client specification.

### Effect Specification XML, Bindings, and StartGate

Every `.fxspec` file is an XML `<nodeWClasses>` document of class `_FxSpec`. All 22,595 game effect files share a common base set of identity, trigger, and placement fields across every node class.

1. Identity fields store `_fxName`, `_fxOwnerName`, `_fxResourceName`, `_fxCritical`, and `_fxCheckDynData`.
2. Lifecycle trigger fields store `_fxWhenToStart`, `_fxStartFxName`, `_fxStartDelay` (`H:MM:SS.mmm`), `_fxStartTick`, `_fxWhenToStop`, `_fxStopFxName`, `_fxStopDelay`, `_fxStopTick`, `_fxHowToStart` (`NORMAL`, `FADEIN`, `FADE_IN`), and `_fxHowToStop` (`NORMAL`, `FADEOUT`, `FADE_OUT`, `HIDE`).
3. All 17 lifecycle trigger names are supported, which are `ONFXSTART`, `ONFXSTOP`, `ONFXTIMEOUT`, `ONTARGETACHIEVED` (with XML alias `ONTARGETINGCOMPLETE`), `ONFXTICK`, `NEVER`, `ONEXPIRE`, `ONCOLLIDE`, `ONLOSTTARGET` (with alias `ONTARGETLOST`), `ONANIMATIONNOTE`, `ONTRANSFORMSTART`, `ONTRANSFORMSTOP`, `ONTRANSFORMREVERSE`, `ONTRANSFORMREPEAT`, `ONTRANSFORMARCAPEX`, `ONMODELFADERREPEAT`, and `ONMODELFADERREVERSE`.
4. Placement fields store `_fxAttachTo`, `_fxAttachBone`, `_fxAttachPosition`, `_fxAttachRotation`, `_fxAttachRelative`, `_fxStartLoc`, `_fxStartLocBone`, `_fxStartLocOffset`, `_fxOffset`, `_fxRotation`, `_fxScale`, `_fxOffsetScaleInfluence`, `_fxUniformOffsetScale`, `_fxUseBodyTypeScale`, and `_fxUseGroupScale`.
5. `_fxStartIF` tables store exact-case condition pairs (`KEY = VALUE`) and dynamic data bindings (`@key` mapped to a named node field) that apply only when `_fxCheckDynData` is true.

In `M1`, `crates/fmt_swtor/src/fxspec.rs` added `fade_out_on_fx_stop: bool` on `FxModel`, which parses `_fxFadeOutOnFxStop`. It also added `MultiTargetBehavior` (`Normal`, `Chained`, `Sequence`, `Spread`) across master groups and child groups, and explicitly keeps the four retired empty node lists (`_fxAnimationCmdList`, `_fxFlareList`, `_fxMirrorList`, `_fxZapList`) empty.

### Curves, Ranges, and Procedural Parameters

Effect and particle files express scalar, vector, and color parameters as constants, Gaussian ranges `<min,max,mid,bias>`, keyed curves `[t:value:interp]mode;duration`, 2D nested curves `2[t_emit:[t_part:value:interp]...]`, Perlin noise parameters `P(octaves)<min,max,A(s),B(s),C(s),start>`, or trigonometric sine parameters `~SINE(min=...,max=...,...)`.

All 8 HeroEngine curve interpolation modes are implemented. Those modes are `LINEAR`, `HOLD`, cubic inverted `EASE_IN` defined as `1 - (1 - t)^3`, cubic `EASE_OUT` defined as `t^3`, `SMOOTH` defined as `t^2 * (3 - 2 * t)`, cubic Bezier `TWIST`, inverted quadratic `SQUARE` defined as `1 - (1 - t)^2`, and quadratic `INV_SQUARE` defined as `t^2`. Trailing play modes (`O` for Once, `L` for Loop, and `P` for PingPong) and `;duration` period overrides are preserved.

In `M1`, `crates/fmt_swtor/src/fxspec.rs` fixed `parse_color` to accept `<r,g,b,a>` bracket syntax alongside `#r,g,b,a` and `r,g,b,a`. It also fixed `parse_color_curve` so multi-slice two-stage timelines (`2[t_emit:[t_part:#r,g,b,a:interp]...]`) construct keyframes across every outer emitter-age slice instead of collapsing to only the first slice. `parse_color_curve_2d` preserves full two-axis emitter-by-particle evaluation.

## All Seventeen Effect Specification Node Lists

Every `.fxspec` document contains one root `_fxMasterGroup` and zero or more entries across sixteen list tags. Thirteen list types contain active combat data, and four list types are retired and always empty across all 22,595 game effect files.

### Active Node Types

1. **`_fxMasterGroup` (Root Controller).** This root node controls whole-effect timing via `_fxTimeOut`, `_fxTimerType` (`NEVERFIRE`, `ONESHOT`, `TICKER`), `_fxFireRate`, `_fxMultiTargetBehavior` (`NORMAL`, `CHAINED`, `SEQUENCE`, `SPREAD`), `_fxCloneStartMethod`, and `_fxCloneStartDelay`. It ignores `_fxControlScript`. When the master timeout expires, the effect cancels all timers and destroys itself immediately. When the master group stops, it emits `ONFXSTOP` and schedules destruction 5.0 seconds later unless an authored master timeout is already pending. An empty `_fxTimerType` defaults to `ONESHOT`, and a fire rate of `0` never arms a timer.
2. **`_fxList` (Child Groups).** Child groups provide timing containers using the same timer types, fire rates, timeouts, and multi-target behaviors as the master group. A group timeout raises `ONFXTIMEOUT` without stopping the group or its children. Stopping a group raises `ONFXSTOP` and cancels its fire-rate timer without stopping child nodes, because each child stops only on its own stop trigger.
3. **`_fxEmitterList` (Particle Emitters and Dummy Anchors).** This node spawns `.prt` particle systems (`BASIC_EMITTER`, `BILLBOARD_POINT`, `GRANNY`, `FXSPEC`, `DUMMY_EMITTER`). Extra fields cover `_fxSpeed`, `_fxTargetName`, `_fxTargetBoneName`, `_fxFacing`, `_fxTolerance`, `_fxTintColor`, `_fxUseHue`, `_fxParticleLifeSpanModifier`, `_fxTrailDecayModifier`, `_fxParticleScaleInfluence`, `_fxUniformParticleScale`, `_fxDrawOrder`, `_fxSlowZSort`, and `_fxHowToStop`. Stopping a `NORMAL` or `FADEOUT` emitter halts new emissions and lets living particles finish their lifespans, whereas stopping a `HIDE` emitter removes living particles immediately. In `M2`, `swtor_world/src/fx.rs` removed the `.clamp(0.05, 5.0)` and `.clamp(0.04, 12.0)` lifespan clamps so `LifeSpan = 0.0` lives until emitter stop. It also preserved `emit_at_death_tree` and `do_child_emitter`, separated `emitter_use_hue` from `.UseParticleHueing`, and enforced the single-axis scale rule so `XScale2D` and `YScale2D` default to `(1.0, 1.0)` unless both curves are present.
4. **`_fxModelList` (3D Effect Models).** This node spawns `.gr2` 3D effect geometry with `_fxDiffuseColor`, `_fxAmbientColor`, `_fxAmbientType`, `_fxUseHue`, `_fxHowToStartModel`, `_fxFadeInTime`, `_fxFadeInCurve`, `_fxHowToStopModel`, `_fxFadeOutTime`, `_fxFadeOutCurve`, `_fxFadeOutOnFxStop`, `_fxCollidable`, `_fxIgnoreExternalProjectors`, and shadow flags. In `M2`, `swtor_world/src/fx.rs` removed the clamped `0.8` to `4.0` second model duration guesses by setting `duration = f32::INFINITY`. It gated `_fxAmbientColor` multiplication on explicit color ambient types (`CUSTOM`, `COLOR`, `VALUE`, `SPECIFIED`, `STATIC`, `CONSTANT`) instead of multiplying when `_fxAmbientType` is `STAGE` or empty, removed legacy `burst_count` model burst fields, and preserved `fade_out_on_fx_stop`. In `M4`, `viewer_bodies` deleted `build_debris_skip`, the `fx_only_projector` fake material hack, the `burst_count` loop, and legacy `FxTimedMesh` physics fields, while keeping models alive past `t = 1.0` until stopped or faded out (`FadeOutOnFxStop` and `FADEOUT`) and animating `AnimatedVFX*`, `AnimatedUV*`, and `AnimatedFlipbook*` colors per frame.
5. **`_fxProjectorList` (Planar, UVSPACE, and Volume Projectors).** This node projects one or two decal layers (`_layer1`) across `PLANAR`, `DUAL_PLANAR`, `UVSPACE`, `STATICCUBE_PLANAR`, `CUBE`, `CYLINDER`, and `STATICCUBE` shapes using `ADDITIVE` or `ALPHABLEND` primary modes and `ADD`, `ALPHABLEND`, or `MULT` layer-1 combine modes. In `M2`, `swtor_world/src/fx.rs` replaced the clamped `0.8` to `4.0` second duration guess with `f32::INFINITY`, replaced midpoint-baked `color_intensity` scalars with `Curve<f32>` on both layers, and wired `hue_stops` through `swtor_world::fx_hue::gradient_to_particle_hues`. In `M4`, `viewer_bodies` fixed `ModelsInFxOnly` projector half-extent bounds (`scale * 0.5`), removed the `blades` saber-color workaround, unified UVSPACE and character-only projectors with `FxProjectorFresnel` and `color_intensity` curves without forced two-sided overrides or clamps, enforced `IgnoreExternalProjectors`, normalized `n_proj`, upgraded `projector_decal.wgsl` to 4-stop hue ramps, and separated `geom0` from `intensity` in layer alpha evaluation.
6. **`_fxLightList` (`OMNI` and `SPOT` FX Lights).** This node spawns dynamic point and spot lights with `_fxColor`, `_fxIntensity`, `_fxRange`, `_fxInnerAngle`, `_fxOuterAngle`, `_fxFadeIn`, `_fxFadeOut`, `_fxHowToStart`, `_fxHowToStop`, `_fxFalloff`, `_fxIllumMap`, and `_fxRampMap`. In `M2`, `swtor_world/src/fx.rs` removed the `intensity.sample(0.5)` and `color.sample(0.5)` midpoint bakes, the invented DDS luminance loop, the `"edge"` `1.15` multiplier, the 4.5-metre character range cap, and the `0.35` to `4.0` second duration guesses (`duration = f32::INFINITY`). It preserved `Curve<f32>` intensity and `Curve<[f32; 4]>` color, stored raw `range_he` in HeroEngine units, and wired `_fxUseHue` across every keyframe of `color`. In `M4`, `FxPointLight` evaluates animated `intensity` and `color` curves per frame, converts `range_he * 10.0` via `eval_light_params`, persists until stopped, and supports stop fade-out ramps.
7. **`_fxLightningList` (Procedural Beams and Arcs).** This node renders spline-tessellated energy ribbons between source and `_fxTargetName`. In `M1`, `crates/fmt_swtor/src/fxlightning.rs` trimmed boolean flag strings and verified parsing of `_fxEnvelopeShape`, `_fxLightningShape` (including Perlin noise axis flags), `_fxAdditionalLightLength`, `_fxAdditionalLightWidth`, `_fxAdditionalLightHeight`, `_fxTileTexture`, `_fxUseAlphaBlend`, `_fxUseHue`, `_fxUseTextureHueing`, and `_fxTextureHueRamp`. In `M2`, `swtor_world/src/fx.rs` preserved `multi_target_mode` and unified `hue_stops` via `fx_hue::gradient_to_particle_hues`. In `M4`, `lightning.rs` wired `_fxUseAlphaBlend` `(SrcAlpha, OneMinusSrcAlpha)` versus `(One, One)` blend specialization, `_fxTileTexture` repeat or clamp sampler addressing, Perlin noise spatial versus time axis evaluation, linked light bounds, `_fxUseHue` 4-stop hue ramps, and multi-target chaining (`Chained`, `Sequence`, `Spread`).
8. **`_fxTransformerList` (Position, Rotation, and Scale Animators).** This node animates `_fxAssetName` over `_trDuration` with `_trRepeatCount` repeats, optional `_trReverse` reversal, per-axis or shared curves across all 8 curve modes, shortest-angle rotation wrapping in `[-180, 180]` degrees, and `StartLoc` to `TargetLoc` world interpolation. A transformer stops itself when its transform completes and raises `ONTRANSFORMSTART`, `ONTRANSFORMSTOP`, `ONTRANSFORMREPEAT`, and `ONTRANSFORMREVERSE`.
9. **`_fxTransformArcList` (Parabolic Arc Movers).** This node moves `_fxAssetName` along a parabolic arc from `_fxStartLoc` to `_fxTargetLoc` over `_fxDuration` with apex height `0.5 * |dy| + _fxArcSize` and optional `_fxRotateWithArc`. It raises `ONTRANSFORMARCAPEX` at `t = 0.5` and `ONTRANSFORMSTOP` at `t = 1.0` without stopping itself.
10. **`_fxAttacherList` (Dynamic Reparenting).** This node reparents `_fxAttachThis` onto `_fxAttachTo` (and applies `_fxAttachBone`, `_fxAttachPosition`, `_fxAttachRotation`, and `_fxAttachRelative`) when triggered. When `_fxAttachTo` is `DEFAULT` or empty, it detaches the node into world space. In `M4`, `StartAttacher` normalizes child local scale against parent world scale so scaled parents do not distort attached children.
11. **`_fxModelFaderList` (Model Opacity Faders).** This node animates the opacity of `_fxAssetName` (a named model node, `CASTER`, or `TARGET`) from `_mfStart` to `_mfTarget` over `_mfDuration` using `_mfCurveType`, `_mfRepeatCount`, `_mfReverse`, and `_mfReverseCurve`. It raises `ONMODELFADERREPEAT` and `ONMODELFADERREVERSE` without stopping itself, and `M4` propagates runtime fader alpha into `AnimatedVFX*`, `AnimatedUV*`, and `AnimatedFlipbook*` materials.
12. **`_fxFollowerList` (Spring and Lazy Followers).** This node tracks `Follow_Target` (and `Follow_Target_Bone`, `Position_Offset`, and `Rotation_Offset`) using per-axis movement modes (`MATCH`, `FOLLOW`, `NONE`), speeds, drift clamps, rotation follow with `atan2(sin, cos)` shortest-angle wrapping, and velocity curves (`LINEAR`, `EASE_IN`, `SMOOTH`).
13. **`_fx3DSoundList` and `_fxSoundList` (Wwise Audio Nodes).** These nodes play Wwise events from `_fxResourceName` (supporting comma-separated `Play,Stop` pairs) or `_fxAudioStartEvent` and `_fxAudioStopEvent` with start/stop delays, 3D attenuation distances, `_fxVolumeOutsideCones`, and stop-driven `_fxFadeOutLength` fade-out ramps.

### Retired Node Lists

Four legacy list tags exist in the `.fxspec` schema but have zero runtime classes and zero entries across all 22,595 shipped effect files. Those four retired list tags are `_fxAnimationCmdList`, `_fxFlareList`, `_fxMirrorList`, and `_fxZapList`. `crates/fmt_swtor/src/fxspec.rs` drops any elements under those four tags and keeps their lists empty.

## Particle Specification Properties and Simulation Contracts

All 36,804 `.prt` files use `[SETTINGS]` key-value pairs (`.Property=Value`). Distances in `.prt` files use HeroEngine decametre units where `1.0` unit equals `10.0` world metres. In `M1`, `crates/fmt_swtor/src/fxparticle.rs` expanded `ParticleSpec` and `ParticleSpec::read` to parse and expose every active `.prt` property with exact client constructor defaults.

### Particle Types

Every `.prt` file declares `.ParticleType`.

1. `BASIC_EMITTER` spawns child particles from `.EmitSpec` at `.EmitFrequency` with `.NumberToEmit` particles per emission up to `.MaxActiveEmissions` (`0` means unlimited).
2. `BILLBOARD_POINT` renders a camera-facing or axis-oriented 2D quad particle.
3. `GRANNY` renders a 3D `.gr2` mesh particle using `.GrannyFileName`, `.Scale3D`, `.UniformScale3D`, `.InitialRotation3D`, `.DeltaRotation3D`, `.DeltaRotationUseLocalSpace`, and `.AmbientColor`.
4. `FXSPEC` spawns nested `.fxspec` effect graphs from `.EmitFXSpec`.
5. `DUMMY_EMITTER` acts as an invisible transform anchor for child nodes and emits no particles.
6. `RAIN_EMITTER`, `PLANT_EMITTER`, and `EMITTER_MAP` are parsed as valid enum variants (`NumberToPlant`, `Suppression`, `MinEmitAlpha`, `MaxEmitAlpha`) and produce no combat billboard emissions.

### Emitter Shapes and Spawning Properties

Emitter emission volume and birth properties cover six groups of fields.

- `.EmitterShape` selects `Point`, `Box`, `Cylinder` (aliased to `Capsule`), `Ellipsoid`, `Spray`, or `Capsule`.
- Shape geometry fields read `.EmitterRadius`, `.WithinRadius`, `.BoxSize`, `.EllipsoidRadii`, `.SprayAngle`, `.CapsuleRadius`, `.Height`, `.PosZRadius`, `.NegZRadius`, `.DomeAmount`, `.ShellThickness`, and `.InitialParticleVelocity`.
- Timing fields read `.UpdateRate` (`LOW = 0.1 s`, `LOWNORMAL = 1/17.5 s`, `NORMAL = 0.04 s` default, `HIGH = 1/60 s`), `.EmitFrequency`, `.NumberToEmit` (default `1`), `.MaxActiveEmissions` (default `1000`, `0` = unlimited), `.SubFrameParticleDistribution`, and `.MinParticlesPerMeter`.
- Pre-simulation fields read `.RunUp` and `.RunUpCycles`, which `M4` simulates synchronously at spawn so looping ambient and weapon effects begin pre-populated.
- Parent-tracking flags read `.LinkChildren`, `.LinkToCamera`, `.LockRotation`, `.ChildrenInheritMomentum`, and `.AlignToNormal`.
- Sub-emitter fields read `.EmitSpec`, `.EmitFXSpec`, `.EmitAtDeathSpec`, and `.DoChildEmitter`, all of which `M4` implements in `particle_sim.rs`.

### Motion, Force, and Collision Properties

Particle motion, forces, and collisions cover four groups of fields.

- `.LifeSpan` sets particle age in seconds, and `0.0` means the particle lives until its emitter stops or `HIDE` removes it.
- Velocity and force fields read `.Trajectory`, `.Motion`, `.Drag` (step multiplier `1.0 - Drag`), and `.Buoyancy` (default missing `0.0` sinks, `1.0` is neutral, and vertical acceleration is `(1.0 - Buoyancy) * -5.0 m/s^2`).
- Attractor fields read `.AttractorPosition`, `.AttractorStrength` (inverse-square pull `strength / max(1e-5, dist_sq)`), `.CollideWithAttractor` (arrival within `0.1` HeroEngine units or swept-segment intersection in `[0, 1]`), and `.UseChaseTarget` (wired in `M4` to track target position per frame).
- Collision and wind fields read `.CollisionResponse` (`COLLIDE_IGNORE` default, `COLLIDE_DIE`, `COLLIDE_STOP`, `COLLIDE_BOUNCE`, `COLLIDE_BOUNCEDIE`, using `0.5` restitution, `-0.15 m/s` rest threshold, and `-0.03 m` surface offset, wired in `M4` to `Walk` terrain height queries), `.WindMultiplier` (default `1.0`), and `.WindColorVariation` (default `80.0`).

### Orientation, Sizing, Flipbook, Color, Alpha Erosion, Lighting, Blend, and Trail Properties

Visual, shader, and trail properties in `ParticleSpec` cover eight groups of fields.

- Orientation and sorting properties read `.OrientationAxis` (`NONE`, `X`, `Y`, `Z`, `XYZ`), `.LieFlat`, `.AlignToTrajectory` (wired for both billboards and `GRANNY` models in `M4`), `.BackFace` (default `true`), `.Fast`, `.FastGrass`, `.Sort` (default `true`), `.DepthBias` (default `1.0`), and `.BlurFactor`.
- Size and pivot properties read `.Size2D` (default missing `0.01`, values below `1e-5` become `0.0`, values above `1000.0` become `1.0`), `.ResizeEachUpdate` (default `true`), `.XScale2D`, `.YScale2D` (single-axis fallback keeps `(1.0, 1.0)` when only one axis is authored), `.ScaleEachUpdate` (default `true`, cached per particle when false in `M4`), `.UPivotOffset`, `.VPivotOffset`, `.InitialRotation2D` (degrees), and `.DeltaRotation2D` (radians/s).
- Distance scaling and fade properties read `.MinDistanceFromCamera`, `.MaxDistanceFromCamera` (default `0.0`, treated as `20.0` HeroEngine units or `200.0` m when `0`), `.AlphaFalloff` (planar distance check for `OrientationAxis::XYZ` in `M4`), `.FarAlphaFalloff`, `.ScaleClampDistance`, `.DistanceScaleAdjustment` (default `1.0`), and `.DistanceRateAdjustment` (default `1.0`).
- Flipbook properties read `.TextureName`, `.RowSize` (default `1`), `.ColumnSize` (default `1`), `.TextureNumber`, `.StartFrame` (`-1` picks random), `.FrameMoveDirection` (`0` picks random non-repeating frame, `1` forward, `-1` reverse), and `.AnimationSpeed` (seconds per frame). In `M2`, `swtor_world/src/fx.rs` removed the filename `_4x4` heuristic that previously overwrote authored `RowSize = 1` and `ColumnSize = 1`.
- Alpha erosion and secondary mask properties read `.TextureName2`, `.Texture2Atlassed`, `.Texture2AnimBlend`, `.AlphaTestReference`, `.AlphaThresholdRange`, and `.AlphaRefUsesEmitterLifeSpan`, which `M4` binds into `SoftParticleExt`.
- Lighting and soft-particle properties read `.UseLighting`, `.LightMultiplier` (default `1.0`), `.NormalCurvature` (default `0.0`), `.DirectionalShadowCastingStyle` (default `3`), `.OmniShadowCastingStyle` (default `3`), `.UseSoftParticles`, `.SoftParticle_MaxDepth`, `.SoftParticle_Sharpness`, `.IgnoreFog`, and `.RespectFog` (default `true`).
- Color, hueing, and weapon texture override properties read `.DiffuseColor`, `.AmbientColor`, `.AnimatedTintColor`, `.ColorInfluence` (default `1.0`), `.UseParticleHueing`, `.ParticleHueColors`, `.ParticleHue0` through `.ParticleHue3` (defaulting to `(0.0, 0.25, 0.5, 0.75)` splats), `.SpecifyTexturePerWeaponColor`, `.Texture_{Red,Orange,Yellow,Green,Blue,Purple,White}`, `.TextureNum_*`, `.SpecifyTrailTexturePerWeaponColor`, and `.TrailTexture_*`.
- Blend state, bloom, and trail properties read `.SourceBlend` (`blend_factor`, default `5` = `D3DBLEND_SRCALPHA`), `.DestBlend` (default `2` = `D3DBLEND_ONE`), `.BloomMode` (`0 = NONE`, `1 = LOW`, `2 = MEDIUM` default, `3 = HIGH`, `4 = GLOWONLY`, `5 = FULLBASE_MEDIUM`), `.DoTrail`, `.DoSecondaryTrail`, `.TrailTexture`, `.TrailDecay`, `.TrailAddRate` (default `0.0`), `.TrailLengthModifier`, `.TrailColor1` through `.TrailColor4`, `.TrailVertex1`, `.TrailVertex2`, `.SecondaryTrailVertex1`, and `.SecondaryTrailVertex2`.

## Dependent Rendering Shaders, Fresnel Formulas, and Blend Contracts

Every combat FX shader and every standard character and world shader that FX depend on was audited for Fresnel formulas, color-space conversions, alpha clipping, hue ramp packing, and GPU blend states.

### Unified Four-Stop Hue Packer

In `M2`, `swtor_world/src/fx_hue.rs::gradient_to_particle_hues` was standardized as the single 4-stop hue packer across `swtor_world` and `viewer_bodies`. Given a color curve, it uses the first four keyframes when `len <= 4` and skips index `0` (`&keys[1..]`) when `len > 4`, repeating the trailing keyframe if fewer than four remain. It clamps stop `0`'s luminance coordinate `.w` above `-1.0` (`t <= -1.0` becomes `-0.999`, preserving negative stops) and enforces strictly increasing subsequent stops with `(f64::from(prev_t) + 0.001) as f32`. In `M4`, `viewer_bodies/src/fx/materials.rs::client_hue_stops` delegates directly to `gradient_to_particle_hues`.

### `AnimatedVFX` Shader Family

The `AnimatedVFX`, `AnimatedVFXAlphaBlend`, `AnimatedVFXHueable`, and `AnimatedVFXAlphaBlendHueable` shaders are implemented in `crates/viewer/src/animated_vfx.rs` and `animated_vfx.wgsl` (`M3` updated, and `M4` aligned linear data-map uploads and runtime color updates).

Layer 1 (`DiffuseMap`) uploads as sRGB (`Rgba8UnormSrgb`) and converts back to gamma in shader via `pow(max(s1.rgb, 0.0), vec3(1.0 / 2.2))`. Distortion (`rotation_map1`), Layer 2 (`AnimatedTexture1`), and Layer 3 (`AnimatedTexture2`) upload as linear (`Rgba8Unorm`, `linear = true`) across both `viewer` and `viewer_bodies` (`texture_addressed_linear` / `decode_dds_to_image_linear`) so they remain in raw authored gamma values without double-gamma conversion.

Fragment time is `globals.time + vfx.clock_offset` (`ClockRandomOffset.x`). After distortion UV perturbation and HSLA blending of Layers 1 through 3, fragments with `acc.a < alpha_ref` discard. Next, if `is_hueable` is set, the 3-to-4-stop `eval_particle_hue` ramp evaluates with luminance `lum = 0.33 * R + 0.34 * G + 0.33 * B` before multiplying by `vfx.flat_colour.rgb * material.base_color.rgb` and before Fresnel shading.

When `fresnel_enable` is active, `fresnel_v` starts as `normalize(view_vec)`, and if distortion is active it adds `vfx.fresnel_params.w * dist_normal` without re-normalizing `fresnel_v`. Signed span clamping preserves negative spans via `raw_span = z - x` and `span = select(min(raw_span, -1e-4), max(raw_span, 1e-4), raw_span >= 0.0)`. The Fresnel curve computes `f_term = clamp((1.0 + x - abs(dot(n, fresnel_v))) / span, 0.0, 1.0)` and `f = pow(f_term, max(y, 1e-4))`, and `blend_layer(vec4(colour, alpha), mix(fresnel_hue0, fresnel_hue1, f), fresnel_blend_modes.x, fresnel_blend_modes.y)` modulates both color and alpha.

Output alpha is `clamp(min(alpha, diffuse_alpha_max) * flat_colour.a * material.base_color.a, 0.0, 1.0)`, and linear color is `pow(max(colour, 0.0), vec3(2.2)) * (bloom.x + bloom.y * 10.0)`. `AnimatedVfxExt::specialize` specializes `BlendState::ALPHA_BLENDING` (`(SrcAlpha, OneMinusSrcAlpha)`) with `depth_write_enabled = false` for `*AlphaBlend*` variants, outputting un-premultiplied `vec4(linear_col, alpha)`. For additive variants, it specializes `(One, One)` color and alpha blend with `depth_write_enabled = false`, strips `PREMULTIPLY_ALPHA` and `BLEND_PREMULTIPLIED_ALPHA`, and outputs `vec4(linear_col * alpha, 0.0)`. Opaque materials disable blending with `depth_write_enabled = true`.

### `AnimatedUV` Shader Family

The `AnimatedUV`, `AnimatedUVAlphaBlend`, `AnimatedUVHueable`, and `AnimatedUVAlphaBlendHueable` shaders are implemented in `crates/fmt_swtor/src/mat.rs` (`M1`), `crates/swtor_world/src/materials.rs` (`M2`), `crates/viewer/src/animated_uv.rs` and `animated_uv.wgsl` (`M3`), and `crates/viewer_fx/src/fx/spawn_nodes.rs` (`M4`).

All four shader permutations parse and dispatch through `AnimatedUvExt` instead of falling back to `StandardMaterial`. Layer 1 (`base_color_texture`) decodes back to gamma, runs optional 3-stop `eval_particle_hue` (`0.33, 0.34, 0.33` luminance) for `*Hueable` variants, multiplies `tint0`, `flat_colour`, and `material.base_color`, adds `(one.rgb - 0.5) * tint1.x * 0.5`, and combines Layer 2 multiplicatively on `*AlphaBlend*` or by `mix` on additive. Fresnel samples `fresnel_texture` at `(dot(N, V)^2, 0.5)` scaled by `scroll2.z` and mixes `hue0` and `hue1`. `AnimatedUvExt::specialize` uses `BlendState::ALPHA_BLENDING` with `vec4(linear_col, alpha)` for `*AlphaBlend*` and `(One, One)` (stripping Bevy premultiply shader defs) with `vec4(linear_col * alpha, 0.0)` for additive variants.

### `AnimatedFlipbook` Shader Family

The `AnimatedFlipbook`, `AnimatedFlipbookAlphaBlend`, `AnimatedFlipbookHueable`, and `AnimatedFlipbookAlphaBlendHueable` shaders were newly implemented in `crates/fmt_swtor/src/mat.rs` (`M1`), `crates/swtor_world/src/materials.rs` (`M2`), `crates/viewer/src/animated_flipbook.rs` and `animated_flipbook.wgsl` (`M3`), and `crates/viewer_fx/src/fx/spawn_nodes.rs` (`M4`).

The shader reads `AnimatedFlipbookParams` (`cols, rows, variable_fps_mode, fps`), `FlipbookStartFrame`, `FlipbookUsingRandomStartFrame`, `FlipbookEnableLooping`, and `CrossFadeBlend`. It uses `textureSampleGrad` across adjacent atlas tiles when `CrossFadeBlend` is active and clips when `sampled.a < alpha_ref`. It converts sRGB `DiffuseMap` back to gamma, applies optional 3-stop `eval_particle_hue` (`0.33, 0.34, 0.33`) for `*Hueable`, multiplies by `flat_colour * tint_color * material.base_color`, clamps alpha by `DiffuseTextureAlphaMax`, scales linear color by `(bloom.x + bloom.y * 10.0)`, and specializes `(One, One)` additive (`vec4(linear_col * alpha, 0.0)`) versus `BlendState::ALPHA_BLENDING` (`vec4(linear_col, alpha)`).

### `ProjectorDecal` Shaders

`ProjectorDecal` (`Projection_*`) is implemented in `crates/viewer_fx/src/fx/materials.rs` and `projector_decal.wgsl` (`M4` finalized).

Each layer normalizes `n_proj = (world_to_proj * vec4(n, 0.0)).xyz` before computing `angle_term` so non-uniform projector scaling never distorts surface-normal falloff. Each layer computes signed projector-space Fresnel `fres = clamp(dot(n, v) * (facing - edge) + edge, 0.0, 1.0)`, volume edge feather `box = clamp(abs(local) * -4.0 + 4.0, 0.0, 1.0)` over the outer 25% of bounds (or cylindrical radial and vertical feather for `box_falloff == 3`), and surface-normal angle term `clamp((nz - cos(stop)) / (cos(start) - cos(stop)), 0.0, 1.0)`. Optional 4-stop hue ramping (`eval_hue_4stop` using `hue0` through `hue3` and `layer1_hue0` through `layer1_hue3`) evaluates `(0.33, 0.34, 0.33)` luminance. Layer color scales by `geom * intensity`, while layer alpha scales by `geom` alone (`layer0_alpha = base.a * geom0`). Layers combine by `ADD` (`layer0 + layer1`, luminance clip `< 1/128`), `ALPHABLEND` (`mix(layer0, layer1, layer1_alpha)` and `mix(layer0_alpha, 1.0, layer1_alpha)`, alpha clip `< 1/128`), or `MULT` (`layer0 * layer1` and `layer0_alpha * layer1_alpha`, alpha clip `< 1/128`). Additive projectors specialize `(One, One)` `BlendState`.

### `Particle` Shaders

`Particle*` shaders are implemented in `crates/viewer_fx/src/soft_particle.wgsl` and `fx/materials.rs` (`M4` finalized).

`SoftParticleKey` specializes five GPU blend pipelines from `.SourceBlend` and `.DestBlend`, covering opaque `(One, Zero)`, un-premultiplied additive `(One, One)` with `is_additive = 1`, alpha-weighted additive `(SrcAlpha, One)` with `is_additive = 2`, multiplicative `(DestColor, Zero)`, and standard alpha blend `(SrcAlpha, InvSrcAlpha)` with `is_additive = 0`. Premultiply shader definitions are stripped on `(One, One)`, `(SrcAlpha, One)`, and multiplicative pipelines. Under `is_additive == 1` (`(One, One)`), second-texture mask, radial blur, and soft-depth fade scale both RGB and alpha, whereas under `is_additive == 2` (`(SrcAlpha, One)`) and `is_additive == 0` (`(SrcAlpha, InvSrcAlpha)`) those fades scale alpha alone so RGB is not double-attenuated.

The fragment shader evaluates an optional 4-stop hue ramp (`0.33, 0.34, 0.33` luminance) multiplied by vertex color and `material.base_color.rgb`. It discards fragments with `alpha < 0.0078125` (`1/128`) and additive fragments (`is_additive != 0`) with luminance below `0.0078125`. It supports second-texture multiply masks or alpha-erosion dissolve (`m.r < erode_threshold`), and evaluates `ParticleLit*` directional ramp `u = clamp(dot(bent_n, key_dir) * 0.484375 + 0.5, 0.0, 1.0)` with radial `normal_curvature` normal bending. It applies optional `.Reflect` rim `pow(rim, 2.2) * reflect_strength`, scales by `bloom_gain`, attenuates additive fog by `0.75`, applies `.BlurFactor` radial edge fade, and fades soft-particle depth intersection over `[0, max_depth]` with power `sharpness`, relaxing smoothly back to `1.0` between 150 m and 190 m view distance.

### `BlasterBolt` Shader

`BlasterBolt` is implemented in `crates/viewer_fx/src/blaster.rs` and `blaster_bolt.wgsl` (`M4` finalized).

`BlasterBoltExt::specialize` binds `(One, One)` additive blending and strips `PREMULTIPLY_ALPHA` and `BLEND_PREMULTIPLIED_ALPHA` shader definitions. In `blaster_bolt.wgsl`, textured bolts multiply `base.rgb *= base.a` before computing `(0.33, 0.34, 0.33)` luminance for the 3-stop hue ramp, discard below `alpha_cutoff` (`0.0079`), scale by `bloom_gain`, and attenuate fog by `0.75`.

### `Holo` Shader

`Holo` was updated in `M3` (`crates/viewer/src/hologram.rs` and `hologram.wgsl`). `M3` removed the non-SWTOR `NdotV` Fresnel rim term (`0.35 * rim`), world-space scanlines, and custom `lum_c` and `ndotl` lighting ramp. The shader now applies `Clock`-driven and `vPos.y` horizontal scanline UV glitching (`glitch_gate >= 0.99937`) and static noise bands, clips fragments with `dot(tex_rgb, vec3(0.3333)) < 0.0001`, maps `max(r, g, b)` across the 4-stop `projectorHue3..0` ramp, applies screen-space `vPos.y * 0.0795775` sine scanlines, outputs `alpha = clamp(base.a * 0.6, 0.0, 1.0)` under alpha blending, and disables backface culling via `sync_double_sided_cull_mode`.

### `ForceGhost` and Stealth Shaders

`ForceGhost` and Stealth were updated in `M3` (`crates/viewer/src/force_ghost.rs` and `force_ghost.wgsl`). `extract_character_maps` now retrieves raw linear `gloss_map` via `crate::uber::world_gloss(m.0.id())` before falling back to `metallic_roughness_texture`, ensuring `SkinB`, `HairC`, `Garment`, `GarmentScrolling`, `UberHueable`, and `AtlasChar` pass raw `glossMap` instead of roughness/metallic maps. In Force Ghost capture mode (`render_mode == 0`), the shader outputs `vec4(base.rgb, clamp(min(transparency, gloss.a) * base.a, 0.0, 1.0))` for screen-space separable Gaussian blur and post-composite. In Stealth mode (`render_mode == 1`), it computes `ndv = clamp(abs(dot(n, v)), 0.0, 1.0)` and `rim = pow(1.0 - ndv, 1.8)`, falling back to unmodified diffuse color and unmasked `transparency * base.a` when `gloss.a <= 0.0`.

### `Distortion` and `PostAccumBlend` Shaders

`Distortion` and `PostAccumBlend` are implemented in `crates/viewer_fx/src/distortion.rs` / `distortion.wgsl` and `accum_trails.rs` / `post_accum_blend.wgsl`. `Distortion` samples primary and optional secondary distortion maps, discards fragments occluded behind `prepass_depth` in reverse-Z, softly fades at intersections via `smoothstep(0.0, 0.0025, z_diff)`, computes Fresnel `pow(1.0 - abs(dot(N, V)), 2.0)`, discards when `alpha < 0.0078125`, and refracts the screen-space transmission texture. `PostAccumBlend` composites 5 radial back-buffer samples weighted by `pow(max(decay_rate, 0.1), i)` with `CullMode = None`.

### Standard World and Character Shaders

All standard world and character rim and Fresnel formulas (`SkinB`, `HairC`, `Garment`, `GarmentScrolling`, and `Uber`) were verified passing on `061c87e` and preserved untouched by `M3`, except for `sync_double_sided_cull_mode` in `crates/viewer/src/materials.rs`, which `M3` expanded so any `AlphaMode::Blend | AlphaMode::Add` or `double_sided` material forces `cull_mode = None`.

- `SkinB` (`skin.wgsl`) computes `rim_gloss = clamp(dot(gloss.rgb, vec3(1.0)), 0.0, 0.35)`, `rim_up = clamp(N.y + 1.0, 0.0, 1.0)`, `rim_fresnel = clamp((clamp(1.0 - dot(N, V), 0.0, 1.0) - 0.35) * 1.90476, 0.0, 1.0) * base_color.a`, `rim_back = clamp(clamp(-ndotl * 4.0, 0.0, 1.0) + 0.5, 0.0, 1.0)`, and `rim_factor = clamp((0.2 + rim_gloss * 0.2) * rim_up * rim_fresnel * ao * ao, 0.0, 1.0) * rim_back` over `[0, 1]` clamped `lit_srgb`.
- `HairC` (`hair.wgsl`) uses `gloss.rgb * gloss.a` for `gloss_sum` (`[0, 0.35]`), `rim_up = clamp(N.y + 1.0, 0.0, 1.0)`, `rim_fresnel = clamp((clamp(1.0 - dot(N, V), 0.0, 1.0) - 0.1) * 1.2903226, 0.0, 1.0)`, `rim_back`, and `ao * ao`, tinting the rim color by `0.75 + 0.5 * hair_tint_env`.
- `Garment` and `GarmentScrolling` (`garment.wgsl`, `garment_scrolling.wgsl`) compute `rim_fresnel = clamp((clamp(1.0 - dot(N, V), 0.0, 1.0) - 0.25) * 1.6, 0.0, 1.0)`, `rim_base = clamp((0.2 + gloss_sum * 0.2) * rim_up * rim_fresnel, 0.0, 1.0)`, `rim_factor = rim_base * rim_back * ao * ao`, grazing metallic diffuse darkening `(1.0 - 1.5 * rim_base)^2`, and metallic rim suppression `metallic * max(1.0 - 2.0 * rim_base, 0.0)`.
- `Uber` (`swtor_lighting.wgsl`) computes directional rim `rim_gloss = clamp(dot(gloss.rgb, 0.5), 0.0, 1.0) * 0.6 + 0.06` (`+ 0.15` for local lights), `rim_up = clamp(1.1 - N.y * N.y, 0.0, 1.0)`, and `rim_fresnel = clamp((0.5 - abs(dot(N, V))) * 2.5, 0.0, 1.0)` when `abs(dot(N, V)) <= 1.0`.

## Body-Part, Weapon, Socket, and Plane Attachment Mechanisms

Combat effects attach to character skeletons, weapon sub-hierarchies, and world surfaces through five placement mechanisms in `crates/viewer_bodies` (all updated and verified in `M4`).

1. Skeleton bones resolve case-insensitively (`compiled.index_of`) in `bone_on` and fall back to `Bip01` when absent. `OutfitPart` and `SkinnedBody` track `weapon_attachments` (`fx_saber`, `fx_saber_02`, `fx_clash`, `fx_muzzle`, `fx_muzzle_offhand`, `fx_scope`) across `weapon_homes` stow transitions, and `bone_on` checks `weapon_attachments` case-insensitively before `Bip01` fallback across both mainhand and offhand melee and ranged `ActorRole` bindings.
2. `WeaponFxAnchor` aligns the lightsaber root to the blade axis from `fx_saber` toward `fx_clash` (`all_lightsaber_dynamic.fxspec`) and supplies `ON`, `OFF`, `TRAILS`, and `WEAPONHAND` `StartGate` values when weapons ignite, swing, or stow. In `M4`, the fallback `fx_saber` orientation uses the weapon `.gr2` Y column, and verification against `saber_high01_a01_v01.gr2` and `all_lightsaber_dynamic.fxspec` confirmed `Quat::from_rotation_arc(-Vec3::Y, axis)` aligns the `VPivotOffset = -0.82` blade outward along `fx_saber` toward `fx_clash`.
3. In `spawn_placed`, `_fxAttachPosition` scales by `effect_scale * body_type_scale` (when `_fxUseBodyTypeScale` is enabled) in the parent or bone frame without being rotated by `_fxAttachRotation`, while `_fxAttachRotation` rotates the node about its own origin (`L = S * R`). Free world placement scales `_fxStartLocOffset` by `effect_scale`.
4. When an attached `PlacedMover` updates its world-space facing rotation `wr` in `step_mover`, its local `Transform.rotation` computes `parent_world_rot.inverse() * wr`. When `StartAttacher` reparents a child node onto a scaled parent, its local `Transform.scale` divides `child_world.scale` by `parent_world.scale`. `OrientationAxis::XYZ` with `LieFlat` places billboard quads onto the emitter horizontal XZ plane and evaluates `AlphaFalloff` as planar distance rather than radial camera distance.
5. Projector `world_to_proj` transforms map local half-extents `[-0.5 * scale, +0.5 * scale]` into `[-1, +1]` normalized projector space where `n_proj.z` is the projection plane normal. Placeholder `fx_invis_*` and `fx_transparent_d.dds` anchors remain invisible hosts for `ModelsInFxOnly` decals rather than drawing duplicate tinted meshes.

## Landed Parity Fixes by Milestone

### Milestone 1 (`fmt_swtor`)

- `crates/fmt_swtor/src/fxspec.rs` added `FxModel.fade_out_on_fx_stop` (`_fxFadeOutOnFxStop`), added `MultiTargetBehavior` on master and child groups, fixed `parse_color` `<r,g,b,a>` support, fixed `parse_color_curve` so `2[...]` timelines retain all outer slices, and verified retired lists (`_fxAnimationCmdList`, `_fxFlareList`, `_fxMirrorList`, `_fxZapList`) stay empty.
- `crates/fmt_swtor/src/fxparticle.rs` expanded `ParticleSpec` and `ParticleSpec::read` to parse all active `.prt` properties (`RunUpCycles`, `NumberToPlant`, `Suppression`, `MinEmitAlpha`, `MaxEmitAlpha`, `DeltaRotationUseLocalSpace`, `SpecifyTexturePerWeaponColor`, `Texture_*`, `TextureNum_*`, `SpecifyTrailTexturePerWeaponColor`, `TrailTexture_*`, `Texture2Atlassed`, `Texture2AnimBlend`, `AlphaTestReference`, `AlphaThresholdRange`, `AlphaRefUsesEmitterLifeSpan`, `AmbientColor`, `ColorInfluence`, `ParticleHue0..3`, `FastGrass`, `Sort`, `BlurFactor`, `WindMultiplier`, `WindColorVariation`, shadow styles, `LightMultiplier`, `NormalCurvature`) with exact client defaults.
- `crates/fmt_swtor/src/fxlightning.rs` trimmed boolean flag parsing and verified Perlin axis, shape, additional light bounds, tile texture, alpha blend, and hue fields.
- `crates/fmt_swtor/src/mat.rs` added `AnimFlipbook` and `Material::anim_flipbook()` covering all four `AnimatedFlipbook*` shaders, expanded `Material::anim_layers()` across all four `AnimatedUV*` shaders with `ParticleHue0..2`, added `ClockRandomOffset` to `AnimVfx`, and fixed `Material::additive()` so `*AlphaBlend*` variants return `false` while non-blended `AnimatedUV*` and `AnimatedFlipbook*` variants return `true`.

### Milestone 2 (`swtor_world`)

- `crates/swtor_combat_data/src/fx.rs` removed `.clamp(0.05, 5.0)` and `.clamp(0.04, 12.0)` particle lifespan clamps, removed `0.8`, `0.35`, and `4.0` second model, projector, and light duration guesses (`f32::INFINITY`), removed `burst_count` model burst fields, and gated `_fxAmbientColor` on explicit color `_fxAmbientType` values. It also replaced baked midpoint light and projector curves with live `Curve` fields, removed the DDS luminance light multiplier, `"edge"` `1.15` hack, and `4.5 m` character range cap, enforced the single-axis `XScale2D` and `YScale2D` `(1, 1)` fallback rule, removed the `_4x4` filename grid override, preserved `emit_at_death_tree` and `do_child_emitter`, separated `emitter_use_hue` from `use_particle_hueing`, forwarded weapon hue into ranged implicit bindings, and wired `apply_hue` across emitters, models, projectors, lights, and lightning.
- `crates/swtor_combat_data/src/fx_hue.rs` updated `gradient_to_particle_hues` so stop `0` clamps `<= -1.0` to `-0.999` (preserving negative stops) and duplicate stops step by `+0.001`.
- `crates/swtor_world/src/materials.rs` added `ShaderKind::AnimatedFlipbook`, extracted `anim_flipbook`, wired all `*AlphaBlend*` variants to `Alpha::Blend`, and disabled generic `uv_scroll` and `uv_rotation` overrides when flipbook shaders are active.
- `crates/swtor_combat_data/src/appearance_script.rs` added explicit hue resolution across `PlayFX` and `PlayProjectile` commands (`resolve_play_fx_hue`, `resolve_play_fx_params`, `play_fx_hue_curve`) supporting script variables, implicit weapon crystal bindings, and `fxHueOverride`.

### Milestone 3 (`viewer`)

- `crates/viewer/src/animated_vfx.rs` and `animated_vfx.wgsl` added `clock_offset`, `material.base_color` multiplication, unnormalized distortion-perturbed Fresnel vector, signed Fresnel span guard, `eval_particle_hue` moved before `flat_colour` and Fresnel, and `AnimatedVfxExt::specialize` setting `(One, One)` for additive (stripping premultiply defs) versus `(SrcAlpha, OneMinusSrcAlpha)` for `*AlphaBlend*`.
- `crates/viewer/src/animated_uv.rs` and `animated_uv.wgsl` added `*Hueable` 3-stop hue ramp, `material.base_color` support, Layer 2 alpha-blend multiply path, and `AnimatedUvExt::specialize` `(One, One)` additive versus `(SrcAlpha, OneMinusSrcAlpha)` alpha-blend pipelines.
- `crates/viewer/src/animated_flipbook.rs`, `animated_flipbook.wgsl`, `lib.rs`, and `materials.rs` implemented and registered `AnimatedFlipbookPlugin` and `AnimatedFlipbookExt` with crossfade atlas sampling, `AlphaRef` discard, optional 3-stop hue ramp, `BloomMaterialParams`, and `(One, One)` versus `(SrcAlpha, OneMinusSrcAlpha)` blend specialization.
- `crates/viewer/src/hologram.rs` and `hologram.wgsl` aligned `Holo` with `Holo#firstPass` (`Clock` and `vPos.y` horizontal glitch, `0.0001` luma clip, `max(r,g,b)` 4-stop ramp, `vPos.y` scanlines, `alpha = tex.a * 0.6`, and cull-mode disable).
- `crates/viewer/src/force_ghost.rs` and `force_ghost.wgsl` fixed raw linear `gloss_map` lookup via `uber::world_gloss`, enforced `min(transparency, gloss.a)` capture masking, and added diffuse fallback when `gloss.a <= 0.0`.
- `crates/viewer/src/materials.rs` expanded `sync_double_sided_cull_mode` to disable backface culling for all `AlphaMode::Blend` and `AlphaMode::Add` materials, and prevented generic `tint`, `hdr_gain`, and default grey `base_color` overrides from corrupting custom FX shaders.

### Milestone 4 (`viewer_bodies`)

- `crates/viewer_bodies/src/lib.rs`, `driven.rs`, `fx/place.rs`, and `fx/graph.rs` extended `OutfitPart` and `SkinnedBody` with tracked `weapon_attachments` across `weapon_homes` stow transitions, updated `bone_on` to match weapon attachments case-insensitively before `Bip01` fallback across mainhand and offhand roles, scaled `_fxAttachPosition` and free `_fxStartLocOffset` by `effect_scale * body_type_scale` without rotating `_fxAttachPosition`, converted attached `step_mover` rotations into parent local space (`pr.inverse() * wr`), normalized `StartAttacher` scale against parent scale, updated the `fx_saber` fallback orientation to use the weapon `.gr2` Y column, and confirmed on `saber_high01_a01_v01.gr2` and `all_lightsaber_dynamic.fxspec` that `Quat::from_rotation_arc(-Vec3::Y, axis)` aligns the `VPivotOffset = -0.82` blade outward along `fx_saber` toward `fx_clash`.
- `crates/viewer_fx/src/fx/graph.rs`, `spawn_nodes.rs`, and `step.rs` deleted `build_debris_skip` and `FxInstance.debris_skip`, deleted the `fx_only_projector` fake material hack while keeping `fx_invis_*` and `fx_transparent_d.dds` hidden as transform parents and projector hosts, deleted the `burst_count` model-burst loop, removed legacy `FxTimedMesh` physics fields (`velocity`, `delta_rot_3d`, `delta_rot_local`, `buoyancy`, `drag`), enforced G1 persistent lifetimes (`duration = f32::INFINITY`) so `FxTimedMesh` and `FxPointLight` stay active until stopped or faded out (`FadeOutOnFxStop` and `FADEOUT`), and wired `AnimatedVFX*`, `AnimatedUV*`, and `AnimatedFlipbook*` materials with linear data-map uploads and runtime fader and color animation.
- `crates/viewer_fx/src/fx/projectors_lights.rs`, `fx/materials.rs`, `fx/step.rs`, and `projector_decal.wgsl` fixed `ModelsInFxOnly` projector half-extent bounds (`scale * 0.5`), removed the `blades` saber-color workaround, unified the UVSPACE and character-only path with `FxProjectorFresnel` and `color_intensity` curves while removing intensity and duration clamps and forced two-sided overrides, enforced `IgnoreExternalProjectors`, normalized `n_proj`, upgraded `projector_decal.wgsl` and `ProjectorDecalUniform` to 4-stop hue ramps (`eval_hue_4stop`), separated `geom0` from `intensity` in `projector_decal.wgsl`, delegated `client_hue_stops` to `swtor_world::fx_hue::gradient_to_particle_hues`, and animated `FxPointLight` intensity, color curves, `range_he * 10.0`, and stop fade-out.
- `crates/viewer_fx/src/fx/materials.rs`, `fx/particle_sim.rs`, `fx/particles.rs`, and `soft_particle.wgsl` added `texture_addressed_linear` and `decode_dds_to_image_linear` for linear data maps, implemented `EmitAtDeathSpec` (`emit_at_death_tree`), `DoChildEmitter`, `EmitFXSpec` with death stop propagation, `RunUp` and `RunUpCycles` pre-warm, `LifeSpan == 0.0` persistence, `MaxActiveEmissions == 0` unlimited cap, single-axis `(1, 1)` scale fallback, `ScaleEachUpdate = false` caching, `UseChaseTarget`, `Walk` terrain collision, `LinkToCamera`, `AlignToNormal` and `AlignToTrajectory` on `GRANNY` models, `OrientationAxis::XYZ` planar `AlphaFalloff`, `SoftParticleKey` blend-mode specialization across billboards and trails, `TextureName2` erosion, `UseLighting` curvature and ramp terms, and `soft_particle.wgsl` fade parity without RGB double-attenuation under `(SrcAlpha, One)` or `(SrcAlpha, InvSrcAlpha)`.
- `crates/viewer_fx/src/fx/lightning.rs` wired `_fxUseAlphaBlend` `(SrcAlpha, OneMinusSrcAlpha)` versus `(One, One)` blend specialization, `_fxTileTexture` address mode, Perlin noise spatial versus time axis evaluation, linked light bounds, `_fxUseHue` 4-stop hue ramps, and multi-target chaining (`Chained`, `Sequence`, `Spread`).
- `crates/viewer_fx/src/blaster.rs`, `blaster_bolt.wgsl`, and `lib.rs` specialized `BlasterBoltExt` with `(One, One)` additive blending and stripped premultiply shader definitions, fixed textured `base.rgb *= base.a` premultiplication before luminance ramp evaluation in `blaster_bolt.wgsl`, replaced hardcoded player-blue and NPC-red selection with crystal hue resolution (`from_crystal_or_hue`, `fxhuecolors.tbl`, and `saber_colour_from_name`) plus `PlayProjectile` metadata (`ability_projectile_meta`, speed `* 10.0`), and alternated `fx_muzzle` and `fx_muzzle_offhand` for `Weapon::DualPistol`.
- `crates/viewer_fx/src/projectile_oracle.rs` and `blaster.rs` removed `timeout_secs.clamp(0.1, 15.0)`, `speed_m.max(1.0)`, and the `4.0 s` hardcode in `blaster.rs`, and enforced client projectile timing rules (`distance <= speed * 5.0` with a 5.0 s maximum for non-constant-time projectiles, and `time + 1.0 s` expiration for constant-time projectiles).

## Unverified and Deferred Items

The following items remain unverified by automated live-archive execution or visual inspection at this handoff.

1. Headless end-to-end combat ability traces through the compiled engine pipeline against live `.tor` archives (`fx_combat_e2e_traces.rs`) and parallel code and specification reviews were tabled at the user's request on 2026-12-14 so the user can test the build directly.
2. Live visual rendering verification in OpenHero was intentionally withheld per project rule R3 for user confirmation in-game.
3. Multi-target lightning chaining across live multi-target encounters, uneven `Walk` terrain heightfield particle collisions, and in-game appearance of updated `Holo`, `ForceGhost`, `AnimatedVFX*`, `AnimatedUV*`, `AnimatedFlipbook*`, `ProjectorDecal`, `Particle*`, and `BlasterBolt` materials remain unconfirmed visually until the user tests the build.

## Clean-Room Addendum for 2026-12-21 Fixes on `main`

A follow-up parity pass on `main` resolved several remaining defects and corrected two earlier assumptions from the 2026-12-14 pass.

1. **Saber attachment orientation and quad pivot sign.** Earlier notes recorded `Quat::from_rotation_arc(-Vec3::Y, axis)` on `fx_saber` to accommodate `VPivotOffset = -0.82`. Re-checking quad vertex placement showed that `particle_sim.rs` had added `UPivotOffset` and `VPivotOffset` instead of subtracting them, and flipping `-Vec3::Y` inverted blade glows and `+Y` trajectories downward off the hand. `viewer_bodies/src/lib.rs` now aligns `+Vec3::Y` along `fx_saber -> fx_clash`, and `particle_sim.rs` computes `center + rw * (cx - pu) + uh * (cy - pv)`.
2. **Model-only and volume projectors.** `fmt_swtor::fxspec` and `swtor_world::fx` now parse and carry `_fxFalloffAngleStart` and `_fxFalloffAngleStop` as `Curve<f32>` on both projector layers. `viewer_bodies::fx::projectors_lights` and `materials.rs` sample those angle curves per frame, defer `ModelsInFxOnly` overlay gathering across all `_fxModelList` nodes in the effect regardless of `StartModel` or `StartProjector` order, update `world_to_proj` every frame for both `ModelsInFxOnly` and attached CUBE volumes, preserve live `Transform` controllers in `inst.nodes`, and fade `FxDecalShell` on `StopGroup`. `projector_decal.wgsl` samples layer 1's angle term against layer 0's transformed projector normal on single-pass static-cube planar projectors.
3. **Particles, lights, lightning, and creatures.** `particle_sim.rs` evaluates `AlphaRefUsesEmitterLifeSpan` against the emitter's `LifeSpan` read at `(0, 0, 0)` with seed `0`, and despawns `DoChildEmitter` anchor nodes when child emitters finish. `swtor_world::fx` removes dead clamped `ResolvedEmitter` midpoint fields and arbitrary `resolve_projectile_fallback` clamps while keeping defensive `speed <= 0 -> 10.0` m/s and `(12.0 / speed_m).max(0.05)` arc guards and `0.01` projector tile floors. `FxModelBatches`, dead `fx_eval.rs` particle and trail helpers, the `40.0` m `eval_light_params` range cap, and the `spawn_nodes.rs` `0.15` distortion `alpha_max` floor are removed. `lightning.rs` wires effect-level `_fxUseHue` (`hue_stops`) and `multi_target_mode`, `graph.rs` forwards ranged weapon crystal color, and `driven.rs` restores `Role::Attack` fallback for creatures.
4. **Audio, aura looks, and shader test stubs.** `armory.rs` carries `scaled_initial_vol` on `FxSoundFade` and `FxSoundScale` so 2D sound fades do not double-scale volume. `combat_input.rs` and `viewer_bodies::fx` scope `guard_looks` and `end_look_hold` strictly to look appearances and skip empty look-stop emissions. `character_shader_tests.rs` includes `main_pass_viewport` in its mock `View` struct, and `main.rs` orders `graphics::force_shadows_off` before `SimulationLightSystems::CheckLightVisibility`.
5. **Untested visually.** In-game visual and audio confirmation on `main` remains unrun by the team and is left for the user.
