# Visual Effects, Combat Effects, and Particles Runtime Specification

This clean-room specification describes the observable file formats, coordinate conventions, lifecycle triggers, asset bindings, simulation algorithms, shader contracts, audio and camera side effects, and client-versus-server boundaries for Star Wars: The Old Republic visual effects, combat effects, lighting, and particles.

---

## Coordinate Conventions, Units, and Axes

- **World distance scale.** One engine world unit equals `10.0` meters. This scale applies to `.fxspec` offsets, arc heights, light ranges, projector bounds, `.prt` emitter radii, box/ellipsoid/capsule dimensions, trajectories, motion curves, particle sizes, trail vertices, soft-particle depths, camera distances, camera-shake magnitudes, and appearance-script projectile speeds and near-trigger distances.
- **World axes and handedness.** World space is Y-up (`+Y` points up) and uses a left-handed, row-vector convention (`v' = v * M`). Positive rotation angles follow the left-hand rule with the thumb along the positive axis.
- **Euler rotation order.** Scene-node rotations store `(Pitch = x, Yaw = y, Roll = z)` in radians. Rotation matrices compose as `M = R_z(Roll) * R_x(Pitch) * R_y(Yaw)`, which applies Roll around Z, then Pitch around X, then Yaw around Y to a row vector (intrinsic Y-X-Z).
- **Gravity and vertical acceleration.** Particle buoyancy applies `-0.5` world units per second squared (`-5.0 m/s^2`) when `Buoyancy` is `0.0`, is neutral at `1.0`, and rises above `1.0`. Character freefall uses `-2.5` world units per second squared (`-25.0 m/s^2`) with terminal velocity `-7.0` world units per second (`-70.0 m/s`).
- **Time units.** `.fxspec` delays and timeouts use `H:MM:SS.mmm` strings. Appearance-script time intervals (`Duration`, `ConstantTime`, `WarningDuration`, `StartupDuration`) use integer milliseconds. `.prt` lifespans, emit frequencies, trail decay, trail add rate, and curve `;seconds` cycle suffixes use floating-point seconds.
- **Angle units.** `.prt` `InitialRotation2D` is authored in degrees and converted to radians (`* PI / 180`) at spawn. `DeltaRotation2D` integrates directly as `rotation += value * dt`. Transform rotation faders convert between degrees and radians and wrap rotation deltas across `+-360.0` degrees into `[-180.0, +180.0]` for shortest-angle interpolation. Placed `.lit` light cone angles (`InnerAngle`, `OuterAngle`, `ShadowAngle`) are radians; `.fxspec` lights convert degree inputs (`> PI / 2`) to radians.

---

## Client and Server Boundary

- **Server-owned logic.** Damage and healing formulas, cooldown and global cooldown timers, resource costs, buff and debuff ticks, threat tables, combat roll resolution, ability eligibility checks, NPC AI behavior, and server-only ability-package metadata (`ablAbilityDataAIHealthThreshold`, `ablAbilityDataAutoAcquire`, `ablAbilityDataAutoAcquireLearnPath`, `ablAbilityDataActiveDuringAttackWaves`, and `ablAbilityDataTemporaryQuickbarPosition`) execute on the server.
- **Client-owned logic.** Real-time visual effect graph evaluation, `.prt` particle and emitter simulation, ribbon trails, lightning arcs, blaster bolt batching, ground and surface projectors, dynamic FX lights, animation note dispatch, projectile visual interpolation, camera shake, and Wwise audio playback execute on the client.

---

## Stage 1 — Lifecycle Triggers

### 1.1 Ability Packages and Appearance Script Invocation

- **Ability package records (`apc.*`, `apn.*`).** `ablPackageAbilitiesList` (`0x4000_0009_f478_7f5b`) maps ability object IDs to grant records with 12 fields: `ablAbilityDataRequiredLevel` (default `-1`), `ablAbilityDataPriority`, `ablAbilityDataAIChanceToUse` (`1..250`, default `-1`), `ablAbilityDataAIHealthThreshold` (`1..100`, default `-1`), `ablAbilityDataRanks`, `ablAbilityDataPackage`, `ablAbilityDataSpec`, `ablAbilityDataAutoAcquire` (default `false`), `ablAbilityDataAutoAcquireLearnPath` (default `false`), `ablAbilityDataActiveDuringAttackWaves`, `ablAbilityDataTemporaryQuickbarPosition`, and `ablAbilityDataRequiredToughness`.
- **Duplicate package entry resolution.** When two packages list the same ability at different grant levels, the live entry is the one with `AutoAcquireLearnPath` or `AutoAcquire` set; an unflagged duplicate is historical. The `/level/rank` suffix on `abl.*` names identifies the damage or healing scaling table level rather than the grant level.
- **Ability-to-appearance binding.** An ability record (`abl.*`) triggers effect appearance scripts (`epp.*`) either directly through `ABILITY_SCRIPTS` (`0x4000_0002_f5e6_dc5c`) and channel fields, or indirectly through its effect records (`ablEffectIDs`) via appearance actions (effect action type `3`, string parameter `8`).

### 1.2 Appearance Script (`epp.*`) Scheduling and Conditions

- **Immediate and triggered steps.** `effAppearanceSubSchedules` holds a 1-based step list. Steps with `effAppearanceSubScheduleHasTrigger = false` run immediately when the script starts. Triggered steps wait on one of eight maps:
  - Caster animation note (one-shot) and caster animation note (repeatable).
  - Target animation note.
  - Guaranteed steps that fire before script end if their trigger never arrives.
  - Projectile collide by `ProjectileName`, projectile near by `ProjectileName` (within `NearDistance` world units), and projectile timeout by `ProjectileName`.
  - Appearance end steps that run when the script stops or completes.
- **Step conditions (`effAppearanceConditions`).** All conditions on a step must pass for that step to execute. Condition categories cover body type, death blow, combat/cover/stealth/mounted state, combat result (hit, crit, miss, parry, deflect, dodge), target-is-caster, weapon type, script variable, `Else` (executes when the preceding sibling step failed), `RandomChance` (`PercentChance`), target exists, and class.
- **Animation event bridge.** Built-in clip event IDs are `0` (`*BEGIN`), `1` (`*END`), and `2` (`blendout`). Custom events come from `.aam` action tables and compressed `.jba`/`.mph` discrete event tracks. The `SetHitNote` command (`COMMAND_KIND = 10`) fires a hit or animation note synthetically without waiting for an animation clip.

### 1.3 `.fxspec` Node Lifecycle, Triggers, and Budgeting

- **Group timers and sequencing.** Master groups and child groups support `_fxTimeOut` (`H:MM:SS.mmm`), `_fxTimerType` (`NEVERFIRE`, `ONESHOT`, `TICKER`), `_fxFireRate`, `_fxMultiTargetBehavior` (`NORMAL`, `CHAINED`, `SEQUENCE`, `SPREAD`), `_fxCloneStartMethod` (`ONPREDECESSOREND`, `AFTERDELAY`), and `_fxCloneStartDelay`.
- **All 17 `.fxspec` trigger names.** `ONFXSTART`, `ONFXSTOP`, `ONFXTIMEOUT`, `ONTARGETACHIEVED` (XML alias `ONTARGETINGCOMPLETE`), `ONFXTICK`, `NEVER`, `ONEXPIRE`, `ONCOLLIDE`, `ONLOSTTARGET` (`ONTARGETLOST`), `ONANIMATIONNOTE`, `ONTRANSFORMSTART`, `ONTRANSFORMSTOP`, `ONTRANSFORMREVERSE`, `ONTRANSFORMREPEAT`, `ONTRANSFORMARCAPEX`, `ONMODELFADERREPEAT`, and `ONMODELFADERREVERSE`.
- **Start and stop modes.** Start modes are `NORMAL` and `FADEIN` (`FADE_IN`). Stop modes are `NORMAL` (on emitters, stops spawning and lets living particles finish), `FADEOUT` (`FADE_OUT`), and `HIDE` (on emitters, kills living particles immediately). `StopFX` (`COMMAND_KIND = 11`) stops a looping `.fxspec` matching `PlayFX`'s `VarName` and `IsLooping`.
- **Relevance and PD budget controller.** A proportional-derivative controller adjusts a dynamic relevance threshold each frame: `error = 1.0 - active_count / max_fx_limit`, `delta_error = error - prev_error`, and `threshold = clamp(threshold - (error * kp + delta_error * kd) * dt, min_threshold, max_threshold)`. Defaults are `kp = 0.025`, `kd = 0.01`, `fov_scale = 1.0`, `FxLimit` clamped `[5, 50]`, and default relevance tier `3`. Per-FX score is `max(min(1.0, (2.0 * radius) / (d * fov_scale)), 1.0 - d / max_dist)`.
- **Nodes the budget refuses.** OpenHero asks the budget for each node. A refused emitter or model makes no particles and draws no meshes, but its node is still placed and its start event is still raised, because other nodes hang from it, start at it or aim at it. OpenHero leaves the effects of skies, the effects that stand in a room, and the effects their particles start out of the budget. This split into nodes, and these exceptions, are inferred.
  - Tier `0`: unlimited, min `100.0`, max `100.0` world units, threshold `0.0`.
  - Tiers `1` and `2`: limit `5`, min `2.5`, max `5.0` world units (`50 m`), max threshold `0.10`.
  - Tier `3`: limit `10`, min `2.5`, max `7.0` world units (`70 m`), max threshold `0.05`.
  - Tier `4`: limit `25`, min `5.0`, max `10.0` world units (`100 m`), max threshold `0.02`.

---

### 1.4 Effects of Rooms and Placeables

A room places effects with the asset `\engine\fxplaceable.fxp`. A placeable has effects among the rows of its `dyn.` record, and each such row names a `.fxspec` file. Both carry the same settings. Distances and offsets are stored in units of 10 m.

| Setting | Room property | Row key | Value without the setting |
|---|---|---|---|
| Effect file | `0xc2676f38` | the row's visual | none |
| Time to the next start, in seconds | `0xcc788e2d` | `0x3b7ce6ae68fb620c` | 5 |
| Random extra time, in seconds | `0x53a4748e` | `0x6da7fcda839c83c3` | 0 |
| Spread of the start position | `0xa70b0443` | `0x0526708dc12411a8` | 0 |
| Least camera distance | `0x65d2e050` | `0xc4c4127e4600deb3` | 0 |
| Greatest camera distance | `0x5896dcbe` | `0xfc0eaded06f22c85` | 50 (500 m) |
| Starts while out of view | `0xdf62751e` | `0xb60f20aca119abe3` | false |
| Without sound | `0x1f3de3a4` | `0xebf60f818ef08641` | false |
| Paused | `0x4c777864` | follows the row's state | false |
| How the effect ends | `0x08eefc62` | `0xbe5381c987ad1ecd` | runs on |
| Colour override | `0xfe66a912` | `0x9cd8b6a13b310e43` | none |

The game reads the two distances and the out of view setting of a row only when the row also has a text for how the effect ends.

The game looks at each effect every 0.25 seconds. An effect runs while the camera's distance is at least the least distance and below the greatest. It stops when the camera leaves that range or when the effect is paused. A time of 0 to the next start means that the effect starts once and runs until it is stopped. Any other time starts the effect again after that time and a random part of the extra time. A start waits until the effect is in view, unless its setting allows a start out of view.

OpenHero runs these effects in `viewer_area::area_stream::room_effects`. It follows the rules above with these differences, which are chosen and not read from the data:

- A placeable's effect that states no greatest distance runs within 100 m and not within 500 m.
- A running effect stops at 1.1 times its greatest distance, so it does not flicker at the edge.
- An effect starts only in a room that can be seen from the camera's room. Those are the rooms that room lists and the rooms up to two doorways away. From open ground every room counts. An effect stops 3 seconds after its room went out of sight.
- At most 64 places draw an effect at once. The places that are nearest in proportion to their own greatest distance win.
- At most 4 starts of one place play at the same time.
- Two effects at most start in one frame.
- Only an effect of short life waits for the camera to look its way. An endless one starts at once.
- An endless effect does not start again while it still runs.
- The sounds of an endless effect run apart from what it draws. They start at 80% of the distance at which they fall silent. At most 10 places sound at once.
- The lights inside an effect that a room places are left out, because the area's lamps already include them.

The spread moves each start along the effect's own axes, in both directions, and is multiplied by the effect's scale. That the axes are the effect's own and not the area's is an assumption.

A placeable's effect shows in the states its row lists, as a model of the placeable does. What a cutscene shows or hides comes before the state, until the player leaves the area. The effect of a door follows the door when the player opens or closes it.

Effects of sky rooms, of the room behind character select and of phase doors are started by the code that draws those.

## Stage 2 — Asset Binding

- **All 27 appearance-script command kinds (`1..27`).** `1 Invalid`, `2 CameraShake`, `3 DrawWeapon`, `4 IncrementSharedVar`, `5 PlayAnim`, `6 PlayFX`, `7 PlayProjectile`, `8 PlayStunAnim`, `9 Roll`, `10 SetHitNote`, `11 StopFX`, `12 StowWeapon`, `13 TurnWeaponOff`, `14 TurnWeaponOn`, `15 PopWeaponOut`, `16 PopWeaponIn`, `17 PlayGrunt`, `18 ReplayAppearance`, `19 SkipNextResult`, `20 GetNextResult`, `21 SetVar`, `22 PlayBark`, `23 PlaySound`, `24 PlayFFShipFX`, `25 PlayFFShipProjectile`, `26 SetDyeOverride`, and `27 PlayAreaEffectWarningFX`.
- **All 19 actor roles (`1..19`).** `1 Invalid`, `2 Global`, `3 Caster`, `4 Target`, `5 World`, `6 GroundTarget`, `7 PreviousTarget`, `8 Caster_PrimaryMelee`, `9 Caster_SecondaryMelee`, `10 Caster_PrimaryRanged`, `11 Caster_SecondaryRanged`, `12 Target_PrimaryMelee`, `13 Target_SecondaryMelee`, `14 Target_PrimaryRanged`, `15 Target_SecondaryRanged`, `16 Projectile`, `17 CasterOffset`, `18 StraightShot`, and `19 None`.
- **Projectile trajectory enum (`1..5`).** `1 Invalid`, `2 Default` (homing or arc toward target), `3 Ground` (flies to ground target), `4 Straight` (straight line), and `5 Miss` (deflected or miss offset).
- **Dynamic and implicit variable bindings.** `PlayFX`, `PlayProjectile`, and `PlayAreaEffectWarningFX` pass static key-value `DynamicData` pairs, script-variable pairs, and implicit runtime bindings (`EffectCharges`, `TargetRange`, `WeaponSocketMelee`, `WeaponSocketRanged`, `PrimaryMeleeData`, `SecondaryMeleeData`, `PrimaryRangedData`, `SecondaryRangedData`, `ServerTravelTime`, `ResultNumber`, `TrooperAmmoType`, `SeekerDroidRangeScale`). Area-effect warning scripts bind `@Color`, `@AOE_Size`, `@Length_Halved`, `@ConeSweepAngle`, `@ConeRotatePos`, `@ConeRotateNeg`, `@Duration_Warning`, and `@Duration`.
- **Numeric `.fxspec` names.** Bare numeric strings such as `"401"` resolve literally to `/resources/art/fx/fxspec/<number>.fxspec`.
- **Scene attachment and reparenting.** Nodes attach via `_fxAttachTo` (`CASTER`, `TARGET`, `DEFAULT`, `NOTHING`, or another node's `_fxName`), `_fxAttachBone`, `_fxAttachPosition`, `_fxAttachRotation`, `_fxAttachRelative`, `_fxStartLoc`, `_fxStartLocBone`, `_fxStartLocOffset`, `_fxOffset`, `_fxRotation`, and `_fxScale`. Dynamic attachers reparent `_fxAttachThis` onto `_fxAttachTo` after `_fxAttachDelay`, or detach into world space when `_fxAttachTo` is `DEFAULT` or empty.
- **Start order of attached nodes.** A node can start in the same step as the first node of the chain it hangs from. OpenHero starts every node it hangs from first, so it is attached and not left loose. The shuttle that lands on Korriban at the start of the Sith Inquisitor's story needs this rule. The rule is an inference from the data. The original client raises a node's start event while it starts the node, which gives the same order.
- **End of an effect.** An effect that ends takes its nodes, its particle meshes and its endless sounds with it. A sound that ends by itself plays to its end. Ending the endless sounds is an inference, because some of them have no stop event.
- **Body-type and group scale propagation.** Controlled by `_fxUseBodyTypeScale` (loaded dynamically from `<spec>`/`<bounds>` XML data), `_fxUseGroupScale`, `_fxParticleScaleInfluence`, `_fxUniformParticleScale`, `_fxOffsetScaleInfluence`, `_fxUniformOffsetScale`, `_fxParticleLifeSpanModifier`, and `_fxTrailDecayModifier`.
- **Weapon color overrides in `.prt`.** Only texture and trail-texture weapon-color overrides exist in the runtime: `SpecifyTexturePerWeaponColor` selects `Texture_{Red,Orange,Yellow,Green,Blue,Purple,White}` and `TextureNum_*` even when `TextureName` is omitted, and `SpecifyTrailTexturePerWeaponColor` selects `TrailTexture_*`.

---

## Stage 3 — Parser Fields and Defaults

### 3.1 `.fxspec` Active Node Lists

1. **Master and child groups (`_fxMasterGroup`, `_fxList`):** `_fxName`, `_fxOwnerName`, `_fxResourceName`, `_fxCritical`, `_fxCheckDynData`, `_fxTimeOut`, `_fxTimerType`, `_fxFireRate`, `_fxControlScript`, `_fxMultiTargetBehavior`, `_fxCloneStartMethod`, `_fxCloneStartDelay`, `_fxStartIF`, plus trigger and attachment fields.
2. **Emitters (`_fxEmitterList`):** `_fxResourceName` (`.prt`), `_fxSpeed`, `_fxTargetName`, `_fxTargetBoneName`, `_fxFacing`, `_fxTolerance`, `_fxTintColor`, `_fxUseHue`, `_fxParticleLifeSpanModifier`, `_fxTrailDecayModifier`, `_fxParticleScaleInfluence`, `_fxUniformParticleScale`, `_fxOffsetScaleInfluence`, `_fxUniformOffsetScale`, `_fxUseBodyTypeScale`, `_fxUseGroupScale`, `_fxDrawOrder`, `_fxSlowZSort`, `_fxHowToStop`.
3. **3D models (`_fxModelList`):** `_fxResourceName` (`.gr2`), `_fxDiffuseColor`, `_fxAmbientColor`, `_fxAmbientType`, `_fxUseHue`, `_fxHowToStartModel`, `_fxFadeInTime`, `_fxFadeInCurve`, `_fxHowToStopModel`, `_fxFadeOutTime`, `_fxFadeOutCurve`, `_fxCollidable`, `_fxIgnoreExternalProjectors`, `_fxDirectionalShadowCastingStyle`, `_fxOmniShadowCastingStyle`.
4. **3D transformers (`_fxTransformerList`):** `_fxAssetName`, `_trDuration`, `_trDelay`, `_trRepeatCount`, `_trReverse`, `_trCurveType`, `_trReverseCurveType`, `_trUseOneCurveType`, `_trUseOneReverseCurve`, `_trApplyCurveToAllAxes`, `_trApplyReverseCurveToAllAxes`, per-axis curve selectors, `_trStart*`, `_trTarget*`, `_trOffset*`, `_trUseOffset*`, `_trIgnore*`, `_trMakeFrameCallbacks`, start/target locators.
5. **Audio (`_fx3DSoundList`, `_fxSoundList`):** `_fxResourceName`, `_fxAudioStartEvent`, `_fxAudioStopEvent`, `_fxVolume`, `_fxVolumeOutsideCones`, `_fxMinDistance`, `_fxMaxDistance`, `_fxCutoffDistance`, `_fxSoundSize`, `_fxIs3D`, `_fxFadeSoundIn`, `_fxFadeSoundOut`, `_fxFadeInLength`, `_fxFadeOutLength`.
6. **Projectors (`_fxProjectorList`):** `_fxProjectionShape` (`PLANAR`, `DUAL_PLANAR`, `UVSPACE`, `STATICCUBE_PLANAR`, `CUBE`, `CYLINDER`, `STATICCUBE`), `_fxProjectionType` (`ADDITIVE`, `ALPHABLEND`), `_fxBlendMode_layer1` (`ADD`, `MULT`, `ALPHABLEND`), layer 0 and `_layer1` textures, colors, intensities, hueing, animated transforms, UV tile/scroll rates, Fresnel and angle falloffs, fade in/out, and target-surface masks (`Objects`, `Heightmaps`, `Characters`, `Caster`, `Target`, `ModelsInFxOnly`, `SpeedTree`, `Water`, `TwoSided`).
7. **Lightning (`_fxLightningList`):** `_fxTextureName`, target/bone, min/max/random width, shape, length and dynamic color, hueing, alpha blend, bloom mode, UV scroll and tile distance, tessellation distance, control-point spacing, recreate time, rise, rotate, travel speed, tension, simulation influence, envelope shape/radii/length/scales, and optional light link.
8. **Dynamic lights (`_fxLightList`):** `_fxLightType` (`OMNI`, `SPOT`), `_fxColor`, `_fxIntensity`, `_fxRange`, `_fxInnerAngle`, `_fxOuterAngle`, `_fxFadeIn`, `_fxFadeOut`, `_fxHowToStart`, `_fxHowToStop`, `_fxFalloff`, `_fxIllumMap`, `_fxRampMap`, and surface-lit flags.
9. **Dynamic attachers (`_fxAttacherList`), model faders (`_fxModelFaderList`), arc animators (`_fxTransformArcList`), and followers (`_fxFollowerList`):** Reparent targets, opacity fader start/target/duration/curves, arc height/duration/rotation, and per-axis follower modes (`MATCH`, `FOLLOW`, `NONE`), speeds, drift clamps, and velocity curves.

### 3.2 `.prt` Property Defaults

Key default values when a `.prt` file omits a property:
- **Blending and bloom:** `SourceBlend = 5` (`SRCALPHA`), `DestBlend = 2` (`ONE`, additive), `BloomMode = 2` (`MEDIUM`; enum `0 = NONE`, `1 = LOW`, `2 = MEDIUM`, `3 = HIGH`, `4 = GLOWONLY`, `5 = FULLBASE_MEDIUM`), `BackFace = true`, `DepthBias = 1.0`, `BlurFactor = 0.0`, `IgnoreFog = false`, `UseLighting = false`, `UseSoftParticles = false`, `UseParticleHueing = false`.
- **Hue ramp defaults:** `ParticleHue0 = (0.0, 0.0, 0.0, 0.0)`, `ParticleHue1 = (0.25, 0.25, 0.25, 0.25)`, `ParticleHue2 = (0.5, 0.5, 0.5, 0.5)`, `ParticleHue3 = (0.75, 0.75, 0.75, 0.75)`.
- **Emission and lifetime:** `ParticleType = 1` (`BASIC_EMITTER`), `EmitterShape = 1` (`POINT`), `NumberToEmit = 1`, `MaxActiveEmissions = 1000`, `UpdateRate = 0.04` seconds (`25 Hz`), `RunUp = false`, `LinkChildren = false`, `LinkToCamera = false`, `LockRotation = false`, `ChildrenInheritMomentum = false`, `SubFrameParticleDistribution = false`, `MinParticlesPerMeter = 0.0`, `ShellThickness = 1.0`, `InitialParticleVelocity = 0.0`, `AlignToNormal = false`, `WindColorVariation = 80.0`.
- **Billboard and flipbook:** `OrientationAxis = 1` (`NONE`, camera-facing), `LieFlat = false`, `AlignToTrajectory = false`, `ResizeEachUpdate = true`, `ScaleEachUpdate = true`, `XScale2D = 1.0`, `YScale2D = 1.0`, `UPivotOffset = 0.0`, `VPivotOffset = 0.0`, `RowSize = 1`, `ColumnSize = 1`, `StartFrame = 0` (`-1` = random), `FrameMoveDirection = 0`, `AnimationSpeed = 0.0`, `Texture2Atlassed = false`, `Texture2AnimBlend = false`, `AlphaRefUsesEmitterLifeSpan = false`.
- **Distance and collision:** `MinDistanceFromCamera = 0.0`, `MaxDistanceFromCamera = 0.0`, `AlphaFalloff = 0.0`, `FarAlphaFalloff = 0.0`, `ScaleClampDistance = 0.0`, `DistanceScaleAdjustment = 1.0`, `DistanceRateAdjustment = 1.0`, `CollisionResponse = 1` (`COLLIDE_IGNORE`), `CollideWithAttractor = false`, `UseChaseTarget = false`, `DoTrail = false`, `DoSecondaryTrail = false`, `DeltaRotationUseLocalSpace = false`.
- **Velocity separation:** `Trajectory` sets initial spawn velocity; `Motion` is evaluated per frame as an additive velocity offset.

### 3.3 Placed Light (`.lit`) Schema and Parameter Syntax

- **`LightType` enum:** `0 = Undefined`, `1 = DIRECTIONAL`, `2 = OMNI`, `3 = SPOT`, `4 = PROJECTED`, `5 = UNKNOWN`, `6 = END_VALUE`.
- **Clamp bounds:** `ShadowAngle` clamps to `[0.7853982, 1.5707964]` rad (`45..90` deg), `ShadowDeadZone` has a minimum of `0.01`, and `CubeShadows` is disabled.
- **Parameter syntax:** 1D curves use `[t:value:interp]...` plus loop mode (`O` Once/clamp, `L` Loop, `P` PingPong) and optional `;seconds` cycle period. 2D curves use `2[t_emit:[t_part:#r,g,b,a:interp]...]`. Gaussian ranges use `<min,max,sigma,bias>`.

---

## Stage 4 — Simulation Math

### 4.1 Curve Interpolation and Procedural Parameters

- **8 curve interpolation modes (`t in [0, 1]`, `u = 1 - t`):**
  - `0` (`LINEAR` / `L`): `a + (b - a) * t`
  - `1` (`HOLD` / `H`): `a`
  - `2` (`EASE_IN` / `I`): `b + (a - b) * (1 - t)^3` (fast start, decelerates into `b`)
  - `3` (`EASE_OUT` / `O`): `a + (b - a) * t^3` (slow start, accelerates out of `a`)
  - `4` (`SMOOTH` / `S`): `a + (b - a) * (3t^2 - 2t^3)`
  - `5` (`TWIST` / `T`): `a*u^3 + 3*b*u^2*t + 3*a*u*t^2 + b*t^3` (cubic Bezier `(a, b, a, b)`)
  - `6` (`SQUARE` / `Q`): `b + (a - b) * (1 - t)^2`
  - `7` (`INV_SQUARE` / `P`): `a + (b - a) * t^2`
- **Gaussian range (`<min,max,sigma,bias>`):** Shifts the sampling probability window by `shift = 0.5 * bias^5` clamped to `[0, 1]`, draws `p` uniformly in `[max(0, shift), min(1, 1 + shift)]` (clamping exact `0.0 -> 0.001` and `1.0 -> 0.999`), evaluates the Abramowitz and Stegun 26.2.23 rational inverse-normal CDF (`q = min(p, 1 - p)`, `t = sqrt(ln(1 / q^2))`, `z = t - (2.515517 + 0.802853*t + 0.010328*t^2) / (1.0 + 1.432788*t + 0.189269*t^2 + 0.001308*t^3)`, negated when `p > 0.5`), computes `x = z * sigma + bias` (retrying up to 2 times if outside `(-1, 1)`, falling back to uniform random if both miss), and maps `[-1, 1]` to `[min, max]`. Vector Gaussian parameters evaluate three independent scalar Gaussian channels for X, Y, and Z.
- **Perlin noise parameters:** Sample 3D Perlin noise using either `(clock - start_time) * scale` or `world_pos * scale` per axis. Positive octave counts shift `u = noise + 0.5`; non-positive octave counts run turbulence mode with `-octaves` and `u = 2.0 * abs(noise)`. Output is `min + (max - min) * u`.
- **Trigonometric parameters:** Compute `angle = wrap_2pi(t * freq * 2*PI / period + phase)` (skipping division if `period == 0`), then `clamp(sin(angle) * amplitude + offset, min, max)`.
- **HSB Perlin color parameters:** Evaluate four scalar parameters for Hue, Saturation, Brightness, and Alpha, convert HSB to RGB, and write alpha `1.0`.

### 4.2 Emitter Shapes, Particle Physics, Attractors, and Collisions

- **Emitter shapes:**
  - `Point`: samples `EmitterRadius` as full span `(rand01() - 0.5) * radius[axis]` when `WithinRadius == 0`; velocity direction is `normalize(offset)` (or uniform random in `[-1, 1]^3` if offset is zero) scaled by `InitialParticleVelocity`.
  - `Box`: samples within `[-0.5, +0.5] * BoxSize`, restricting to the outer shell `[1 - shell, 1]` on the six faces when `ShellThickness < 1.0`.
  - `Ellipsoid` and `Capsule`: distribute across `[1 - shell, 1]` of their analytic volume and emit radially outward.
  - `Spray`: polar angle `theta = (1.0 - rand01() * shell_thickness) * spray_angle` and uniform azimuth `phi = rand01() * 2 * PI`.
- **Motion integration:** `drag_factor = 1.0 - Drag(age, lifespan)` (skips displacement if `0.0`). `buoyancy_vel += (1.0 - Buoyancy(age, lifespan)) * (-0.5) * dt`. `delta_pos = (velocity + Motion_offset) * dt * drag_factor`, `delta_pos.y += buoyancy_vel * dt * drag_factor`, plus global wind.
- **Attractor force and arrival:** `diff = attractor_pos - pos`, `dist_sq = max(1e-5, dot(diff, diff))`, `velocity += (AttractorStrength / dist_sq) * diff * dt`. Arrival triggers when endpoint `dist_sq < 0.01` (`1.0 m` radius) OR when swept-segment projection `t = dot(attractor - old_pos, new_pos - old_pos) / dot(new_pos - old_pos, new_pos - old_pos)` satisfies `0.0 <= t <= 0.1` (without a perpendicular distance test).
- **Collision response (`1..5`):**
  - `1` (`COLLIDE_IGNORE`): skips raycasts.
  - `2` (`COLLIDE_DIE`): offsets `y -= 0.003` (`3 cm`), emits death children, kills particle.
  - `3` (`COLLIDE_STOP`): zeroes velocity and buoyancy, snaps to hit point, emits at collision, stays alive until lifespan ends.
  - `4` (`COLLIDE_BOUNCE`): if `-0.015 < vel.y + buoyancy_vel < 0.0` (`-0.15 m/s`), settles to rest, zeroes buoyancy, offsets `y -= 0.003`, emits at collision. Otherwise folds buoyancy into `vel.y`, reflects velocity across the hit normal with restitution **`0.5`**, offsets `y -= 0.003`, and emits at collision.
  - `5` (`COLLIDE_BOUNCE_DIE`): identical to `COLLIDE_BOUNCE`, except settling at rest emits death children and kills the particle.

### 4.3 Billboards, Distance Adjustments, Followers, Arcs, Lightning, and Trails

- **Billboard orientation (`OrientationAxis`):** `1` (`NONE`) = full camera-facing; `2` (`X`) = X-axis locked; `3` (`Y`) = Y-axis locked with `+PI/2` offset; `4` (`Z`) = Z-axis locked; `5` (`XYZ`) = emitter-aligned (`LieFlat` places the quad on the horizontal XZ plane with normal `(0, -1, 0)`). `AlignToTrajectory` clamps 2D rotation to `+-PI/2` and projects `pos` and `pos + vel` through the active ViewProjection matrix to orient the quad along screen-space velocity.
- **`DistanceScaleAdjustment`:** Given camera distance `d`, `clamp_dist = ScaleClampDistance`, `max_dist = MaxDistanceFromCamera`, and `start_dist = max(clamp_dist, MinDistanceFromCamera)`: if `max_dist > 0` and `d > max_dist`, scale is `0.0`; else if `max_dist > 0` and `d >= start_dist`, `u = (d - start_dist) / (max_dist - start_dist)` and `scale = lerp(1.0, DistanceScaleAdjustment, u^2)`; else `scale = 1.0`. Finally, if `d < clamp_dist`, returns `min(d / clamp_dist, scale)`.
- **`DistanceRateAdjustment`:** When `MaxDistanceFromCamera != 0` and `d > MinDistanceFromCamera`, `u = (d - MinDistanceFromCamera) / (MaxDistanceFromCamera - MinDistanceFromCamera)`, `factor = max(1e-30, lerp(1.0, DistanceRateAdjustment, u^2))`, and `emit_interval /= factor`.
- **`AlphaFalloff` and `FarAlphaFalloff`:** Starts at `alpha = 1.0`. If `FarAlphaFalloff > 0` and `MaxDistanceFromCamera > FarAlphaFalloff`, fades linearly to `0.0` across `[max(0, MaxDistanceFromCamera - FarAlphaFalloff), MaxDistanceFromCamera]`. If `AlphaFalloff > 0`, computes `d_eff` as perpendicular distance to the emitter XZ plane when `OrientationAxis == 5`, else `d - MinDistanceFromCamera`, and multiplies `alpha` by `clamp(d_eff / AlphaFalloff, 0.0, 1.0)`.
- **Transform faders, arc animators, and followers:** Transform and model faders cycle over `repeat_count` with optional ping-pong reversal and per-axis curve easing. Arc animators split duration in half at `apex = ((start.x + end.x) * 0.5, (start.y + end.y) * 0.5 + abs(start.y - end.y) * 0.5 + arc_size, (start.z + end.z) * 0.5)`. Followers support per-axis modes (`off`, `snap`, `velocity-limited`, `delta-relative`), evaluate `vel = EvalCurve(mode, 0.0, base_vel, min(1.0, abs(delta) / radius))` when curve-driven, snap on overshoot, clamp drift to `max_drift`, and wrap angular comparisons via `atan2(sin(a - bound), cos(a - bound))`.
- **Lightning arcs:** Abort when bolt length `L < 0.001`. Build an orthonormal bolt frame along `(end - start) / L` with world up `(0, 1, 0)` (switching fallback axis when `dir.y > 0.999`). Control-point spacing defaults to `0.25` with a `0.05` floor. Each non-anchor control point advances `cp.t = min(1.0, cp.t + travel_rate * dt)`, rotates `(cp.u, cp.v)` around bolt Z by `rotate_rate * dt`, maps into the bolt envelope scaled by `EnvelopeRadius(cp.t, L)`, adds accumulated vertical rise, and blends toward the target position by `tension`. Ribbon tessellation scrolls `uv_scroll -= dt * UVScrollRate`, subdivides each segment into `(int)(segment_length / TessellationDist + 0.25)` steps using standard Catmull-Rom interpolation (tangents `0.5 * (p2 - p0)` and `0.5 * (p3 - p1)`, linear fallback when `p0 == p1`), and expands each sample into a camera-facing ribbon pair of width `LightningWidth(t, L)`.
- **Ribbon trails:** Sample segments along primary and optional perpendicular secondary vertex pairs, interpolating vertex color linearly across remaining life over `TrailDecay` from head (`TrailColor1`/`2`) to tail (`TrailColor3`/`4`) and scaling alpha linearly by remaining life.

---

## Stage 5 — Rendering and Shaders

### 5.1 Forward Rendering Stages

1. Depth prepass.
2. Shadow maps (up to 8 directional cascades and spot/point shadows; cube shadows disabled).
3. Skyscene.
4. Opaque directional and environment lighting.
5. Per-light additive forward passes.
6. Decals and projectors.
7. Masked and lit transparency.
8. Distance-sorted unlit transparency, particles, trails, lightning, and blaster bolts (`Alpha`, `Additive`, `AdditiveAlpha`, `ColorMult`).
9. Distortion and hologram/Force-ghost overlays.
10. SSAO and blur.
11. Bloom blur and composite with FXAA.
12. Color LUT remap, depth of field, and colorblind post-process.

### 5.2 Shader Uniform Contracts

- **`bloomMaterialParams` (`vec4`):**

| Mode | Name | Bloom Enabled | Bloom Disabled |
| --- | --- | --- | --- |
| `0` | `NONE` | `(1.0, 0.0, 0.0, 0.0)` | `(1.0, 0.0, 0.0, 0.0)` |
| `1` | `LOW` | `(0.8, 0.2, 0.0, 0.0)` | `(0.85, 0.0, 0.0, 0.0)` |
| `2` | `MEDIUM` (default) | `(0.65, 0.5, 0.0, 0.0)` | `(0.775, 0.0, 0.0, 0.0)` |
| `3` | `HIGH` | `(0.5, 1.0, 0.0, 0.0)` | `(0.75, 0.0, 0.0, 0.0)` |
| `4` | `GLOWONLY` | `(0.1, 1.5, 0.0, 0.0)` | `(0.475, 0.0, 0.0, 0.0)` |
| `5` | `FULLBASE_MEDIUM` | `(1.0, 1.0, 0.0, 0.0)` | `(1.25, 0.0, 0.0, 0.0)` |

When bloom is disabled in graphics settings, `0.25 * y` is folded into `x` and `y` is set to `0.0`.
- **`ParticleParams0`:** `(NormalCurvature, LightMultiplier, 0.0, 0.0)` (defaults `(0.0, 1.0, 0.0, 0.0)`).
- **`SecondTextureParticleParams`:** `(tex2_anim_blend_enabled, use_particle_hueing, use_lighting, 0.0)`.
- **`SoftParticleParams`:** `(use_soft_particles, max_depth, sharpness, 0.0)`.
- **Unlit and hued particles:** Alpha-test `tex.a * vertex_alpha >= 1/128` (`0.0078125`) and luminance `0.299*R + 0.587*G + 0.114*B >= 1/128`. Soft particles compute `fade = pow(saturate((scene_depth - particle_depth) / max_depth), sharpness)` and blend to `1.0` over view Z `15.0..19.0` world units (`150..190 m`). Additive fog is scaled by `0.75`. Hue ramps compute luminance `0.33*R + 0.34*G + 0.33*B` across 3-stop ramps (`ParticleHue0..2`, stop positions in `.w`).
- **Lit particles (`ParticleLit`):** Bend the flat billboard face normal toward the normalized radial vector from billboard center by `radial_dist * NormalCurvature`, normalize, compute `NdotL`, sample the lighting ramp at `u = NdotL * 0.484375 + 0.5`, `v = 0.75`, multiply by illumination, falloff, light color, and `LightMultiplier`, discard pixels whose lit RGB sum is below `1/128`, apply soft-particle fade, near-camera fade, and additive fog (`* 0.75`), and split MRT outputs by `bloomMaterialParams.x` (base) and `bloomMaterialParams.y` (bloom).
- **Second-texture particles:** Perform alpha-erosion dissolve `discard(mask.r - threshold)` plus optional `(0.33, 0.34, 0.33)` hue ramp.
- **Dual-planar and cylinder projectors:** Sample up to two layers with independent UV tile/scroll and `(0.33, 0.34, 0.33)` 3-stop hue ramps, apply box-edge feathering `saturate(abs(local_xyz) * -4.0 + 4.0)` across the outer 25% of all three axes, surface-normal falloff (`projectTwoSided` toggles `abs(n.z)` vs. `n.z`), and view-angle Fresnel.
- **Lightning UV convention:** Vertical strip textures run arc length along `V` (`[0, v]` / `[1, v]`).

---

## Stage 6 — Audio and Camera Side Effects

- **Audio dispatch.** `.fxspec` sound nodes dispatch `_fxAudioStartEvent` / `_fxAudioStopEvent` (or comma-separated `Play,Stop` in `_fxResourceName`) with volume, cone attenuation, min/max/cutoff distances, and fade lengths. Appearance scripts trigger Wwise events via `PlaySound` (`DynamicData` `@audio` and `@audiostartdelay`), `PlayGrunt` (`GruntEvent`, `AlwaysPlaySound`), and `PlayBark` (`ConversationFQN`, `ConversationLine`, `BarkBroadcastFilter`).
- **Camera shake.** `CameraShake` (`COMMAND_KIND = 2`) carries `Magnitude` (world units; `0.005` = `5 cm`), `Duration` (ms), and `Actor` (`Global`, `Caster`, `Target`). Camera shake uses `RandomFloat`-based damped linear interpolation rather than a sine wave:
  - Continuous 3D decay mode: decays `mag = max(0.0, mag - decay_rate * dt)`, draws three `(RandomFloat() - 0.5) * mag` offsets, and linearly interpolates the camera offset toward them.
  - Frequency-stepped 2D mode: computes `period = 1.0 / freq`, draws a new 2D `((RandomFloat() - 0.5) * mag, (RandomFloat() - 0.5) * mag, 0.0)` target whenever `elapsed >= period`, linearly interpolates over `elapsed / period`, and eases back to `(0, 0, 0)` on completion.
- **Camera baseline.** Default vertical FOV is `50.0` deg (`0.872665` rad, clamped to `90.0` deg), pitch limits are `+-85.5` deg (`+-1.49226` rad), and collision pullback is `0.05` world units (`0.5 m`) with sphere radius `0.01` world units (`0.1 m`).
- **Dynamic FX lights.** Forward decameter range (`range * 10.0`, clamped `[0.5, 40.0]` m), intensity (zero allowed), and cone angles (degree inputs `> PI / 2` converted to radians, keeping `inner <= outer - 0.02`).

---

## Remaining Server-Side Unknowns

All client-side formats, simulation formulas, shader contracts, and compiled client-script behaviors are specified above. The following server-only ability-package metadata rules are not present in client data or client scripts:

1. Exact comparison direction for `ablAbilityDataAIHealthThreshold` (at-or-below vs. above).
2. Server-side runtime behavior of `ablAbilityDataActiveDuringAttackWaves` and `ablAbilityDataTemporaryQuickbarPosition`.
3. Any server-side behavioral difference between `ablAbilityDataAutoAcquire` and `ablAbilityDataAutoAcquireLearnPath`.
