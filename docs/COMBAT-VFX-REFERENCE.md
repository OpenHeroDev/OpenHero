# Complete Combat Visual Effects Reference

This document records every file format, field, command, enum, and runtime rule used by Star Wars: The Old Republic for combat visual effects, particles, projectiles, and ability animations. Every entry below was verified directly against all 22,595 `.fxspec` files, all 36,804 `.prt` files, all 20,655 `epp.*` GOM objects and `<Appearance>` XML files, all 72 `.aam` animation action tables, the `client.gom` schema, and the `swtor.exe` client binary.

---

## 1. Execution Chain Overview

When a character activates an ability, the game executes visual effects and animations through five layers.

1. The ability GOM record (`abl.*`) lists one or more effect appearance scripts (`epp.*`) in `ABILITY_SCRIPTS` (`0x4000_0002_f5e6_dc5c`) or in direct channel fields.
2. Each `epp.*` GOM record contains an ordered list of steps (`effAppearanceSubSchedules`), optional trigger maps that schedule later steps when animation notes or projectile events fire, and per-step conditions (`effAppearanceConditions`) that filter variants by weapon type, body type, combat result, or script variables.
3. Each step executes a list of commands (`effAppearanceActions`), where each command has a `COMMAND_KIND` (`effAppAction_*` 1..27) and typed parameter maps keyed by `effAppParam_*` (1..123).
4. `PlayAnim` commands invoke named actions in the body's `.aam` action table (`am_humanoid.xml` or creature table), which map to `.jba` clips and `anim_library.mph` event timestamps. Those event timestamps drive the `epp` trigger maps.
5. `PlayFX`, `PlayProjectile`, `PlaySound`, `PlayAreaEffectWarningFX`, and `StopFX` commands instantiate or stop `.fxspec` effect graphs, which in turn spawn `.prt` particle emitters, `.gr2` 3D effect models, ground/surface projectors, point/spot lights, lightning/beam ribbons, dynamic re-parent attachers, transform/arc animators, lazy followers, model alpha faders, and 3D Wwise sounds.

HeroEngine distance scale applies everywhere in `.fxspec`, `.prt`, and `epp` projectile speeds. One HeroEngine unit equals 10.0 metres (`FX_TO_METRES = 10.0`).

---

## 2. Effect Appearance Scripts (`epp.*` GOM and `<Appearance>` XML)

Every `epp.*` object in `swtor_main_global_1.tor` is the binary GOM form of the matching `<Appearance>` XML file.

### 2.1 Top-Level `epp` Fields

| Field ID | GOM Name | Type | Meaning |
|---|---|---|---|
| `0x40000000622500cf` | `eppName` | String | Full dotted script name (`epp.*`). |
| `0x400000008e8e2ce6` | `stepCount` | Int | Total number of steps in `STEPS`. |
| `0x40000000e9ae6b7a` | `effAppearanceSubSchedules` (`STEPS`) | List<Obj> | Ordered list of steps (1-based index). |
| `0x40000000e9ae6b74` | `TRIGGERS` | Map<Int, List<Int>> | Caster animation note ID to step numbers (fires once). |
| `0x40000001abe50c32` | `effAppearanceTriggersRepeatableMap` | Map<Int, Bool> | Step number to yes. A step in this map runs each time its caster animation note arrives. A note step that is not in it runs once. |
| `0x400000019934ceb1` | `effAppearanceTriggersOnTargetAnimationNote` | Map<Int, List<Int>> | Target animation note ID to step numbers. |
| `0x40000000e9ae6b75` | `effAppearanceTriggersGuaranteed` | List<Int> | Steps guaranteed to fire if their trigger never arrives before the script ends. |
| `0x40000001be54e580` | `effAppearanceTriggersOnProjectileCollideByName` | Map<Str, List<Int>> | Projectile name (`effAppParam_ProjectileName`) to step numbers on impact. |
| `0x40000001be54e581` | `effAppearanceTriggersOnProjectileNearByName` | Map<Str, List<Int>> | Projectile name to step numbers when within `NearDistance`. |
| `0x400000091a7779f7` | `effAppearanceTriggersOnProjectileTimeoutByName` | Map<Str, List<Int>> | Projectile name to step numbers if the projectile times out. |
| `0x4000000e617f1d5f` | `effAppearanceTriggersOnAppearanceEnd` | List<Int> | Steps that execute when the appearance script stops or ends. |

### 2.2 Step-Level Fields

| Field ID | GOM Name | Type | Meaning |
|---|---|---|---|
| `0x40000000fb8782f4` | `effAppearanceSubScheduleHasTrigger` | Bool | True when the step waits for a trigger rather than running on script start. |
| `0x40000006efa6aed2` | `effAppearanceActions` (`COMMANDS`) | List<Obj> | Ordered list of commands executed when the step runs. |
| `0x40000006efa6aed3` | `effAppearanceConditions` | List<Obj> | Conditions that must all pass for the step to execute. |

### 2.3 Command and Condition Parameter Map Fields

Both command objects and condition objects store their parameters in seven typed maps keyed by `effAppParam_*` (1-based enum ID).

| Field ID | GOM Name | Value Type |
|---|---|---|
| `0x40000006efa6aecb` | `COMMAND_KIND` | Enum (`effAppAction_*`, 1..27) |
| `0x40000006efa6aed0` | `effAppConditionName` | Enum (`effAppCondition_*`, 1..43) |
| `0x40000006efa6aed7` | `COMMAND_FLOATS` | Map<Enum, Float> |
| `0x40000006efa6aed8` | `COMMAND_INTS` | Map<Enum, Int/Enum> |
| `0x40000006efa6aed9` | `effAppTimeIntervalParams` | Map<Enum, Time (ms)> |
| `0x40000006efa6aeda` | `COMMAND_STRINGS` | Map<Enum, String> |
| `0x40000006efa6aee2` | `effAppBoolParams` | Map<Enum, Bool> |
| `0x40000006efa6aefc` | `effAppStringListParams` | Map<Enum, List<String>> |
| `0x40000006efa6aefd` | `effAppIntListParams` | Map<Enum, List<Int>> |

### 2.4 All 27 Command Kinds (`effAppAction_*`, `client.gom` `0x40000006efa6aec6`)

| ID | Name | Uses | Key Parameters and Behavior |
|---|---|---|---|
| 1 | `Invalid` | 0 | Unused sentinel. |
| 2 | `CameraShake` | 1,630 | `Magnitude` (float 2), `Duration` (time 3 ms), `Actor` (int 4: 2=Global, 3=Caster, 4=Target). Shakes the camera for the audience. |
| 3 | `DrawWeapon` | 263 | Unsheathes the caster's weapon. |
| 4 | `IncrementSharedVar` | 267 | Increments shared variable `VarName` (str 5) on `Actor` (int 4) by `Increment` (int 6) modulo `Modulo` (int 7). Used to alternate hands or gun barrels. |
| 5 | `PlayAnim` | 19,430 | Plays `CasterAnim` (str 11) and/or `TargetAnim` (str 12) or variable anim (str 34/35). Uses `casterClipStart/End/Speed` (floats 87, 88, 103), `targetClipStart/End/Speed` (floats 89, 90, 104), `IsCasterRanged` (int 13: 0/1/2), `PriorityClass` (int 17), `IsCasterFullRotate` (bool 14), `IsTargetFullRotate` (bool 15), `Interrupting` (bool 20), and animation inputs (str/int lists 18, 19, 36, 37, 67, 68). |
| 6 | `PlayFX` | 45,859 | Starts `.fxspec` `fxSpec` (str 21, or variable str 38). Maps `fxCaster` (int 26) and `fxTarget` (int 27) via `effAppActor_*`, target types (ints 28, 29), priority/channel (ints 85, 86), attach bones (strs 22, 23, vars 39, 40), positions (strs 24, 25, vars 41, 42), handle name `VarName` (str 5) for `StopFX`, `IsLooping` (bool 30), static `DynamicData` pairs (str list 31), variable dynamic data (str list 43), and implicit dynamic data bindings (str list 64 paired with `effAppImplicitVar_*` int list 64). |
| 7 | `PlayProjectile` | 4,677 | Launches projectile `fxSpec` (str 21, or var str 38) with `ModelSpec` (str 44, usually `"blaster_bolt"`), `ProjectileName` (str 53, used by collide/near/timeout triggers), `FromActor`/`ToActor` (ints 54, 55), `FromBone`/`ToBone` (strs 56, 46, vars 57, 47), `ProjectileTrajectory` (int 48), `NearDistance` (float 49, HE units), `Speed` (float 50, HE units/s), `StartOffset` (float 78), `ConstantTime` (time 52 ms), `UseServerEstimatedTime` (bool 51), `IsTrackable` (bool 95), plus `DynamicData` (31, 43, 64). A command with an empty effect flies an unseen carrier. Its arrival still triggers the collide steps, and another effect of the same script shows the shot. |
| 8 | `PlayStunAnim` | 488 | Plays target stun loop `StunAnim` (str 8, e.g. `DamageShock`, `DamageCarbonize`, `SpecialDamageChoke`) with `Priority` (int 9). |
| 9 | `Roll` | 2,257 | Weighted random draw into variable `VarName` (str 5) from `VarValues` string list (33) and weight int list (33), with total weight in int (33). Used to randomize target hit bones, slash directions, and barks. |
| 10 | `SetHitNote` | 1,586 | Immediately fires animation/hit note ID `HitNote` (int 10, e.g. 12, 0, 51, 7, 50, 17), triggering any steps waiting on that note. |
| 11 | `StopFX` | 563 | Stops an active looping effect previously stored under `fxHandle` (str 32), matching `PlayFX`'s `VarName` (str 5). |
| 12 | `StowWeapon` | 116 | Sheathes the caster's weapon. |
| 13 | `TurnWeaponOff` | 71 | Retracts lightsaber blade(s). |
| 14 | `TurnWeaponOn` | 186 | Ignites lightsaber blade(s). |
| 15 | `PopWeaponOut` | 1,240 | Snaps weapon in `WeaponSlot` (int 60) into hand on `Actor` (int 4). |
| 16 | `PopWeaponIn` | 2,015 | Snaps weapon in `WeaponSlot` (int 60) back to holster on `Actor` (int 4). |
| 17 | `PlayGrunt` | 2,376 | Plays combat vocal grunt `GruntEvent` (int 77) on `Actor` (int 4), respecting `AlwaysPlaySound` (bool 82). |
| 18 | `ReplayAppearance` | 229 | Replays the appearance script from step 1 (used for continuous looping bursts). |
| 19 | `SkipNextResult` | 22 | Advances past the next queued combat result in multi-hit flurries. |
| 20 | `GetNextResult` | 333 | Pulls the next queued combat result (hit/crit/miss/parry) for multi-hit flurries. |
| 21 | `SetVar` | 2,259 | Sets script variable `VarName` (str 5) to string value `VarValues` (str 33). Used for telegraph colors, durations, radii, and stroke heights. |
| 22 | `PlayBark` | 1,648 | Plays combat voice bark line `ConversationLine` (int 92) from `ConversationFQN` (str 91) with `BarkBroadcastFilter` (int 101). |
| 23 | `PlaySound` | 6,370 | Plays a Wwise audio event directly via `DynamicData` (`@audio`, `@audiostartdelay`) using `audio_ability_general_dummy`, with `fxCaster` (int 26) and `fxTarget` (int 27). |
| 24 | `PlayFFShipFX` | 132 | Galactic Starfighter ship FX (`PlayFX` plus ship component slots 96, 97 and dynamic data package key 100). |
| 25 | `PlayFFShipProjectile` | 34 | Galactic Starfighter ship projectile (`PlayProjectile` plus `ProjectileType` 94 and `FromShipComponent` 98). |
| 26 | `SetDyeOverride` | 6 | Temporarily overrides armor dye (`DyeAppColorID` int 99) between `fxCaster` (26) and `fxTarget` (27). |
| 27 | `PlayAreaEffectWarningFX` | 0* | Renders ground AoE telegraph warnings using `AoeShape` (105), `AoeAnchorType` (106), `AoeAnchorBone` (107), `Radius` (115), `Angle` (116), `Length` (117), `Width` (118), `WarningDuration` (119), `StartupDuration` (120), `AoeStandardVfxType` (122). |

### 2.5 Actor Roles (`effAppActor_*`, `client.gom` `0x40000006efa6aed5`)

| ID | Actor Role | Meaning |
|---|---|---|
| 1 | `Invalid` | Unset. |
| 2 | `Global` | All players / global audience. |
| 3 | `Caster` | Ability caster character node. |
| 4 | `Target` | Ability target character node. |
| 5 | `World` | World origin / fixed world position. |
| 6 | `GroundTarget` | Ground-targeted AoE location (or target feet). |
| 7 | `PreviousTarget` | Previous target in a chain. |
| 8 | `Caster_PrimaryMelee` | Caster's main-hand lightsaber/melee weapon node. |
| 9 | `Caster_SecondaryMelee` | Caster's off-hand melee weapon node. |
| 10 | `Caster_PrimaryRanged` | Caster's main-hand blaster/rifle/cannon weapon node. |
| 11 | `Caster_SecondaryRanged` | Caster's off-hand blaster weapon node. |
| 12 | `Target_PrimaryMelee` | Target's main-hand melee weapon node (used for parries/clashes). |
| 13 | `Target_SecondaryMelee` | Target's off-hand melee weapon node. |
| 14 | `Target_PrimaryRanged` | Target's main-hand ranged weapon node. |
| 15 | `Target_SecondaryRanged` | Target's off-hand ranged weapon node. |
| 16 | `Projectile` | The active projectile entity itself. |
| 17 | `CasterOffset` | Offset relative to caster. |
| 18 | `StraightShot` | Straight forward ray from caster. |
| 19 | `None` | No actor. |

### 2.6 Implicit Dynamic Bindings (`effAppImplicitVar_*`, key 64, `0x4000000753adff6c`)

In `PlayFX` and `PlayProjectile`, `effAppStringListParams[64]` lists `@param` or macro names (such as `WEAPONCOLOR`, `@trDuration`, `@fxDuration`, `@fxFireRate`, `@fxStartDelay`, `@ParticleLifeSpanModifier`, `CRITSWING`), and `effAppIntListParams[64]` lists the corresponding `effAppImplicitVar_*` ID whose runtime value is substituted!

| ID | Implicit Variable | Runtime Value |
|---|---|---|
| 2 | `EffectCharges` | Current stack/charge count. |
| 3 | `TargetRange` | Distance from caster to target in HeroEngine units. |
| 4 | `WeaponSocketMelee` | Melee weapon socket name. |
| 5 | `WeaponSocketRanged` | Ranged weapon socket name. |
| 6 | `PrimaryMeleeData` | Main-hand melee color crystal name (`RED`, `BLUE`, `GREEN`, etc.). |
| 7 | `SecondaryMeleeData` | Off-hand melee color crystal name. |
| 8 | `PrimaryRangedData` | Main-hand ranged color crystal name. |
| 9 | `SecondaryRangedData` | Off-hand ranged color crystal name. |
| 10 | `ServerTravelTime` | Estimated projectile travel duration in seconds (for `@trDuration` / `@fxDuration`). |
| 11 | `ResultNumber` | Multi-hit result index. |
| 12 | `TrooperAmmoType` | Trooper cell/ammo type string. |
| 13 | `SeekerDroidRangeScale` | Seeker droid range scale factor. |

### 2.7 Projectile Trajectory Modes (`effAppProjectileTrajectory_*`, key 48)

1 = `Invalid`, 2 = `Default` (homing/arc toward target), 3 = `Ground` (flies to ground target), 4 = `Straight` (straight line), 5 = `Miss` (deflected/miss offset trajectory).

### 2.8 Step Conditions (`effAppCondition_*`, `0x40000006efa6aece`)

All 43 step conditions are stored in `effAppearanceConditions` (`0x40000006efa6aed3`), with condition type in `effAppConditionName` (`0x40000006efa6aed0`). Key combat conditions include:
- `IfCasterBodyType` (6) / `IfNotCasterBodyType` (7)
- `IfTargetBodyType` (21) / `IfNotTargetBodyType` (22)
- `IfDeathBlow` (8) / `IfNotDeathBlow` (9)
- `IfEffResult` (17) / `IfNotEffResult` (18) — gates hit, crit, miss, parry, deflect, and dodge steps!
- `IfTargetIsCaster` (23) / `IfNotTargetIsCaster` (24)
- `IfWeaponType` (25) / `IfNotWeaponType` (26) — gates single-saber vs dual-wield vs saberstaff vs blaster vs rifle vs cannon steps!
- `IfVar` (27) / `IfNotVar` (28) — compares script variables set by `SetVar`, `Roll`, or `IncrementSharedVar`!
- `Else` (29) — runs if the preceding sibling condition step failed!
- `RandomChance` (30) — percentage roll (`PercentChance` key 80).
- `IfTargetExists` (33) / `IfNotTargetExists` (34), `IsClass` (35), `IfInCombat` (13/14), `IfStealthed` (19/20), `IfInCover` (15/16), `IfMounted` (42/43).

---

## 3. Effect Specification Files (`.fxspec` / `<nodeWClasses>`)

All 22,595 `.fxspec` files share class `_FxSpec`. Every file has `_fxMasterGroup` plus zero or more child lists. Across the entire game, 13 list types contain data (`_fxAnimationCmdList`, `_fxFlareList`, `_fxMirrorList`, and `_fxZapList` are always empty).

### 3.1 Common Node Fields and Lifecycle

Every node across all lists carries:
- Identity: `_fxName`, `_fxOwnerName`, `_fxResourceName`, `_fxCritical`, `_fxCheckDynData`.
- Lifecycle triggers: `_fxWhenToStart`, `_fxStartFxName`, `_fxStartDelay` (`H:MM:SS.mmm`), `_fxStartTick`, `_fxWhenToStop`, `_fxStopFxName`, `_fxStopDelay`, `_fxStopTick`, `_fxHowToStart` (`NORMAL`, `FADEIN`/`FADE_IN`), `_fxHowToStop` (`NORMAL`, `FADEOUT`/`FADE_OUT`, `HIDE`).
- All 17 trigger values (`client.gom` `0x00000011e639ef2c`): `ONFXSTART`, `ONFXSTOP`, `ONFXTIMEOUT`, `ONTARGETACHIEVED` (and XML alias `ONTARGETINGCOMPLETE`), `ONFXTICK`, `NEVER`, `ONEXPIRE`, `ONCOLLIDE`, `ONLOSTTARGET` (`ONTARGETLOST`), `ONANIMATIONNOTE`, `ONTRANSFORMSTART`, `ONTRANSFORMSTOP`, `ONTRANSFORMREVERSE`, `ONTRANSFORMREPEAT`, `ONTRANSFORMARCAPEX`, `ONMODELFADERREPEAT`, `ONMODELFADERREVERSE`.
- Placement: `_fxAttachTo` (`CASTER`, `TARGET`, `DEFAULT`, `NOTHING`, or another node's `_fxName`), `_fxAttachBone`, `_fxAttachPosition`, `_fxAttachRotation`, `_fxAttachRelative`, `_fxStartLoc`, `_fxStartLocBone`, `_fxStartLocOffset`, `_fxOffset`, `_fxRotation`, `_fxScale`, `_fxOffsetScaleInfluence`, `_fxUniformOffsetScale`, `_fxUseBodyTypeScale`, `_fxUseGroupScale`.

### 3.2 HeroEngine Curve Syntax

Scalar curves, color curves, and vec3 curves use `[t:value:interp]` keyframes followed by an optional loop mode character and optional `;duration` in seconds:
- Keyframe interpolation codes: `L` = Linear, `S` = Smooth (Hermite), `I` = Ease-In (quadratic in), `O` = Ease-Out (quadratic out), `H` = Hold (step).
- Trailing loop mode after the final `]`: `O` = Once (clamp at end), `L` = Loop (wrap modulo duration), `P` = PingPong (triangle wave back and forth).
- Optional `;seconds` suffix after the loop mode (for example `[.0:1.0:L][1.0:.0:L]O;.25` or `[.0:.0:L][1.0:6.28:L]L;3.0`): specifies the curve's cycle period in seconds instead of stretching across the parent's full lifetime.
- Nested 2D timelines start with `2[t_emit:[t_part:#r,g,b,a:interp]...]` where the outer curve varies over emitter age and the inner curve varies over particle age.

### 3.3 All 13 Active `_FxSpec` List Types

1. **`_fxMasterGroup` (22,595)** — Root controller: `_fxName`, `_fxTimeOut`, `_fxTimerType` (`NEVERFIRE`, `ONESHOT`, `TICKER`), `_fxFireRate`, `_fxControlScript` (ignore placeholder `testingSkippyOKtodelete`), `_fxMultiTargetBehavior` (`NORMAL`, `CHAINED`, `SEQUENCE`, `SPREAD`), `_fxCloneStartMethod` (`ONPREDECESSOREND`, `AFTERDELAY`), `_fxCloneStartDelay`.
2. **`_fxList` (46,595 groups)** — Child timing/lifecycle groups with the same timer/timeout/multi-target fields as `_fxMasterGroup`.
3. **`_fxEmitterList` (233,204 emitters)** — Spawns `.prt` particle systems or dummy nodes. Extra fields: `_fxSpeed`, `_fxTargetName`, `_fxTargetBoneName`, `_fxFacing`, `_fxTolerance`, `_fxTintColor`, `_fxUseHue`, `_fxParticleLifeSpanModifier`, `_fxTrailDecayModifier`, `_fxParticleScaleInfluence`, `_fxUniformParticleScale`, `_fxDrawOrder`, `_fxSlowZSort`, `_fxHowToStop` (`NORMAL` lets existing particles finish; `HIDE` kills them immediately).
4. **`_fxModelList` (66,741 models)** — Spawns `.gr2` 3D effect geometry. Extra fields: `_fxDiffuseColor`, `_fxAmbientColor`, `_fxUseHue`, `_fxHowToStartModel` (`NORMAL`, `FADE_IN`), `_fxFadeInTime`, `_fxFadeInCurve`, `_fxHowToStopModel` (`NORMAL`, `FADE_OUT`), `_fxFadeOutTime`, `_fxFadeOutCurve`, `_fxCollidable`, `_fxIgnoreExternalProjectors`, `_fxDirectionalShadowCastingStyle`, `_fxOmniShadowCastingStyle`.
5. **`_fxTransformerList` (62,244 transformers)** — Animates `_fxAssetName`'s position, rotation, and scale over `_trDuration`, repeating `_trRepeatCount` times, optionally reversing (`_trReverse`). Supports 8 curve types (`LINEAR`, `SMOOTH`, `EASE_IN`, `EASE_OUT`, `SQUARE`, `INV_SQUARE`, `TWIST`, `HOLD`), per-axis curves when `_trUseOneCurveType=false`, reverse curve `_trReverseCurveType`, offset vs absolute modes (`_trUseOffsetPosition/Rotation/Scale`), ignore flags (`_trIgnorePosition/Rotation/Scale`), and `_fxStartLoc`/`_fxTargetLoc` (+ bones) for world-space point-to-point motion.
6. **`_fx3DSoundList` (18,975) and `_fxSoundList` (24)** — Triggers Wwise events from `_fxResourceName` (often `"Play_...,Stop_..."`) or `_fxAudioStartEvent` / `_fxAudioStopEvent`, with `_fxVolume`, `_fxMinDistance`, `_fxMaxDistance`, `_fxCutoffDistance`, `_fxSoundSize`, `_fxIs3D`, `_fxFadeInLength`, `_fxFadeOutLength`.
7. **`_fxProjectorList` (10,708 projectors)** — Projects 1 or 2 decal layers (`_layer1`) onto ground/objects/characters. Shapes: `PLANAR`, `DUAL_PLANAR`, `UVSPACE`, `STATICCUBE_PLANAR`, `CUBE`, `CYLINDER`, `STATICCUBE`. Modes: `ADDITIVE`, `ALPHABLEND` (layer 1 also `ADD`, `MULT`, `ALPHABLEND`). Animated fields: `_fxAnimatedScale`, `_fxAnimatedPosition`, `_fxAnimatedRotation`, `_fxAnimatedFullRotationDeg`, `_fxFadeIn`, `_fxFadeOut`, `_fxProjectionColor`, `_fxProjectionColorIntensity`, `_fxProjectorHueRamp` (gated by `_fxProjectorUseHueing`), `_fxUScrollRate`, `_fxVScrollRate`, `_fxUTileRate`, `_fxVTileRate`, `_fxFresnelEdge`, `_fxFresnelFacing`, `_fxFalloffAngleStart`, `_fxFalloffAngleStop`, and target filter flags (`_fxProjectOnObjects`, `_fxProjectOnHeightmaps`, `_fxProjectOnCharacters`, `_fxProjectOnCaster`, `_fxProjectOnTarget`, `_fxProjectOnModelsInFxOnly`, `_fxProjectTwoSided`).
8. **`_fxLightningList` (7,445 beams/arcs)** — Renders procedural lightning/energy beams between source (`_fxAttachTo`/`_fxStartLoc`) and destination (`_fxTargetName`). Key fields: `_fxTextureName` (vertical strip: arc length along V), `_fxLightningMinWidth`, `_fxLightningMaxWidth`, `_fxLightningRandomWidthPercent`, `_fxLightningShape` (width profile curve along length), `_fxLightningLengthColor`, `_fxLightningLengthColorRampStart`, `_fxLightningLengthColorRange`, `_fxLightningDynamicColor`, `_fxTextureHueRamp` (gated by `_fxUseTextureHueing`), `_fxUseAlphaBlend` (false = additive, true = alpha blend), `_fxBloomMode`, `_fxUVScrollRate`, `_fxTileTexture`, `_fxTextureTileDist`, `_fxRandomInitialUV`, `_fxAnimateTexture`, `_fxTextureAnimationTimer`, `_fxTessellationDist`, `_fxCPointSpacing`, `_fxCPointRecreateTime`, `_fxCPointRisePerSec`, `_fxCPointRotateDegPerSec`, `_fxCPointTravelDistPerSec`, `_fxCPointTension`, `_fxCPointSimulationInfluence`, `_fxEnvelopeShape`, `_fxEnvelopeMinRadius`, `_fxEnvelopeMaxRadius`, `_fxEnvelopeLength`, `_fxEnvelopeWidthAmt`, `_fxEnvelopeHeightAmt`, `_fxEnvelopeDepthAmt`, and optional linked `_fxLightName`.
9. **`_fxLightList` (3,762 lights)** — Dynamic `OMNI` (3,162) or `SPOT` (600) lights with `_fxColor`, `_fxIntensity`, `_fxRange`, `_fxInnerAngle`, `_fxOuterAngle`, `_fxFadeIn`, `_fxFadeOut`, `_fxHowToStart`/`Stop`, `_fxFalloff`, `_fxIllumMap`, `_fxRampMap`.
10. **`_fxAttacherList` (2,489 attachers)** — Dynamically reparents `_fxAttachThis` onto `_fxAttachTo` (and `_fxAttachBone`, `_fxAttachPosition`, `_fxAttachRotation`, `_fxAttachRelative`) when triggered. When `_fxAttachTo` is `DEFAULT` or empty, detaches the node into world space so projectiles or lingering effects stop following the caster!
11. **`_fxModelFaderList` (1,559 faders)** — Animates alpha of `_fxAssetName` (a model node, `CASTER`, or `TARGET`) from `_mfStart` to `_mfTarget` over `_mfDuration` using `_mfCurveType`, `_mfRepeatCount`, `_mfReverse`, `_mfReverseCurve`.
12. **`_fxTransformArcList` (308 arcs)** — Moves `_fxAssetName` along a parabolic arc from `_fxStartLoc` (+ `_fxStartLocBone`, `_fxOffset`) to `_fxTargetLoc` (+ `_fxTargetLocBone`, `_fxTargetOffset`) over `_fxDuration` with apex height `_fxArcSize` and optional `_fxRotateWithArc`.
13. **`_fxFollowerList` (141 followers)** — Lazy/spring follower that moves `_fxAssetName` toward `Follow_Target` (+ `Follow_Target_Bone`, `Position_Offset`, `Rotation_Offset`). Uses per-axis `X/Y/Z_Movement_Mode` (`MATCH`, `FOLLOW`, `NONE`), `X/Y/Z_Movement_Speed`, `X/Y/Z_Rotation_Mode`, `Rotation_Speed`, `X/Y/Z_Limit_Drift`, `X/Y/Z_Drift_Min/Max`, `X/Y/Z_Max_Drift_Distance`, and `X/Y/Z_Use_Velocity_Curve` (`LINEAR`, `EASE_IN`, `SMOOTH`) with `X/Y/Z_Velocity_Curve_Radius`.

---

## 4. Particle Specification Files (`.prt`)

All 36,804 `.prt` files use `[SETTINGS]` with `.Property=Value` pairs (155 distinct keys verified against both the archives and `swtor.exe`).

### 4.1 Particle Types (`.ParticleType`)

- `BASIC_EMITTER` (18,359): Spawns child particles from `.EmitSpec` at `.EmitFrequency` (seconds per emit) with `.NumberToEmit` per tick, up to `.MaxActiveEmissions`.
- `BILLBOARD_POINT` (16,455): Camera-aligned or axis-aligned 2D billboard particle.
- `GRANNY` (892): 3D `.gr2` mesh particle (`.GrannyFileName`, `.Scale3D`, `.UniformScale3D`, `.InitialRotation3D`, `.DeltaRotation3D`, `.AmbientColor`).
- `FXSPEC` (766): Spawns full nested `.fxspec` instances from `.EmitFXSpec` across the emitter's shape/radius.
- `DUMMY_EMITTER` (325): Invisible scene-graph anchor/mover node used as a parent for other FX nodes.

### 4.2 Emitter Shapes and Spawning

- `.EmitterShape`: `Point`, `Box` (`.BoxSize`), `Cylinder` (`.EmitterRadius`, `.Height`), `Ellipsoid` (`.EllipsoidRadii`), `Spray` (`.SprayAngle`), `Capsule` (`.CapsuleRadius`, `.Height`, `.PosZRadius`, `.NegZRadius`, `.DomeAmount`).
- `.ShellThickness` (hollow shell bias), `.WithinRadius`, `.InitialParticleVelocity`, `.AlignToNormal`, `.LinkChildren` (particles move in emitter local space), `.LinkToCamera`, `.LockRotation`, `.ChildrenInheritMomentum`, `.RunUp` / `.RunUpCycles`, `.SubFrameParticleDistribution`, `.MinParticlesPerMeter`, `.DoChildEmitter` (spawns `.EmitSpec` or `.EmitFXSpec` from each particle), `.EmitAtDeathSpec` (burst `.prt` on particle death).

### 4.3 Motion and Physics

- `.LifeSpan` (seconds, scalar or `<min,max,mid,bias>`), `.Trajectory` (initial velocity vec3 or per-axis ranges, HE units/s), `.Motion` (acceleration/velocity vec3 curve), `.Buoyancy` (vertical acceleration; `1.0` = neutral, `<1` sinks, `>1` rises), `.Drag` (linear velocity damping), `.AttractorPosition`, `.AttractorStrength`, `.CollideWithAttractor`, `.UseChaseTarget`, `.CollisionResponse` (`COLLIDE_IGNORE`, `COLLIDE_BOUNCE`, `COLLIDE_STOP`, `COLLIDE_DIE`, `COLLIDE_BOUNCEDIE`), `.WindMultiplier`.

### 4.4 Billboard Visuals, Color, Flipbook, and Alpha Erosion

- Orientation: `.OrientationAxis` (`XYZ`, `X`, `Y`, `Z`, `NONE`), `.LieFlat` (horizontal XZ plane), `.AlignToTrajectory` (stretches/rotates quad along velocity), `.BackFace`.
- Size and pivot: `.Size2D` (scalar curve, HE units), `.XScale2D`, `.YScale2D`, `.ResizeEachUpdate`, `.ScaleEachUpdate`, `.UPivotOffset`, `.VPivotOffset` (quad pivot shift in UV space), `.InitialRotation2D` (degrees), `.DeltaRotation2D` (deg/s or revolutions/s), `.DepthBias`, `.BlurFactor`.
- Distance culling/scaling: `.MinDistanceFromCamera`, `.MaxDistanceFromCamera`, `.AlphaFalloff`, `.FarAlphaFalloff`, `.DistanceScaleAdjustment`, `.DistanceRateAdjustment`, `.ScaleClampDistance`.
- Blending and glow: `.SourceBlend` and `.DestBlend` (`D3DBLEND_*`), `.BloomMode` (`NONE`, `LOW`, `MEDIUM`, `HIGH`, `GLOWONLY`, `FULLBASE_MEDIUM`), `.UseLighting`, `.LightMultiplier`, `.NormalCurvature`, `.IgnoreFog`, `.RespectFog`, `.Sort`.
- Color and hueing: `.DiffuseColor` (RGBA curve or 2D timeline), `.AnimatedTintColor` (additional tint curve), `.UseParticleHueing` + `.ParticleHueColors` (luminance-to-RGBA gradient map).
- Soft particles: `.UseSoftParticles`, `.SoftParticle_MaxDepth` (HE units), `.SoftParticle_Sharpness`.
- Flipbook animation: `.TextureName`, `.RowSize`, `.ColumnSize`, `.TextureNumber` (1-based static sub-tile index when >0), `.StartFrame` (`-1` = random starting frame), `.AnimationSpeed` (frames/s or cycles), `.FrameMoveDirection` (`0` = hold/default, `1` = forward, `-1` = reverse).
- Alpha erosion: `.TextureName2`, `.Texture2Atlassed`, `.Texture2AnimBlend`, `.AlphaTestReference` (scalar curve 0..1), `.AlphaThresholdRange`, `.AlphaRefUsesEmitterLifeSpan`.
- Weapon color overrides: `.UseWeaponColor` + `.WeaponColor_{Red,Orange,Yellow,Green,Blue,Purple,White}`, `.SpecifyTexturePerWeaponColor` + `.Texture_*` + `.TextureNum_*`, `.SpecifyTrailTexturePerWeaponColor` + `.TrailTexture_*`.

### 4.5 Trails and Secondary Trails

- `.DoTrail`, `.TrailTexture`, `.TrailDecay` (seconds), `.TrailAddRate` (min seconds between ribbon samples), `.TrailLengthModifier`.
- `.TrailVertex1` and `.TrailVertex2`: local-space ribbon edge endpoints (HE units, may contain `<min,max,mid,bias>` ranges).
- `.TrailColor1`, `.TrailColor2` (head edge colors at vertices 1 and 2) and `.TrailColor3`, `.TrailColor4` (tail edge colors at vertices 1 and 2).
- `.DoSecondaryTrail`, `.SecondaryTrailVertex1`, `.SecondaryTrailVertex2`: perpendicular cross-plane ribbon endpoints.

---

## 5. Animation Action Tables (`.aam`)

All 72 `.aam` files define `<header>`, `<events>` (clip event IDs that fire `epp` triggers), `<inputs>`, `<tracks>`, `<masks>`, `<networks>`, and `<actions>`. Each `<action>` carries `name`, `animName`, `actionProvider`, `actionStateKey`, `blendInTime`, `blendOutTime`, `fullBody`, `locked`, `ambient`, `ambientTerminator`, `alwaysPlayImmediately`, `doubleAction`, `stopCurrentAction`, `holdPastEnd`, `mask`, plus child `<sa path="..."/>`, `<rq request="..."/>`, `<in name="..." value="..."/>`, `<cp name="..." value="..." speed="..."/>`, `<mk maskname="..."/>`, and `<conditions>`.

---

## 6. High-Impact Gaps Identified for Immediate Integration

1. **`epp` `COMMAND_KIND = 23` (`PlaySound`)**: 6,370 combat audio commands were previously skipped because `epp.rs` only handled kind 6.
2. **`epp` `effAppImplicitVar_*` (key 64)**: `epp.rs` previously emitted raw integer enum IDs (`"10"`, `"8"`, `"6"`) as string parameter values instead of resolving `ServerTravelTime`, `PrimaryMeleeData`, `PrimaryRangedData`, etc.
3. **`epp` `PlayProjectile` key 49**: Previously misinterpreted as parabolic arc height; `client.gom` proves key 49 is `effAppParam_NearDistance`, while key 48 is `ProjectileTrajectory` and key 78 is `StartOffset`.
4. **`epp` `effAppActor_*` roles (keys 26, 27, 54, 55)**: Previously only handled `3` (`Caster`) and `4` (`Target`), dropping `6` (`GroundTarget`), `5` (`World`), `8/9` (`Caster_Primary/SecondaryMelee`), `10/11` (`Caster_Primary/SecondaryRanged`), and `12..15` (`Target_*`).
5. **`epp` `StopFX` (kind 11) and `PlayFX` handle (`VarName` key 5)**: 563 explicit stop-effect commands and handle names were ignored.
6. **`epp` `CameraShake` (kind 2), `SetHitNote` (kind 10), `SetVar` (kind 21), `Roll` (kind 9), `TurnWeaponOn/Off` (kinds 13/14), `PopWeaponOut/In` (kinds 15/16), `PlayStunAnim` (kind 8), and step conditions (`effAppearanceConditions`)**: Previously unread, causing wrong weapon/variant steps to fire simultaneously and missing weapon/camera/hit-note timing.
7. **`_fxFollowerList` parser mismatch**: `fxspec.rs` read `_fxAttachTo`/`_fxTargetName`/`_fxSpeed` instead of the real fields (`Follow_Target`, `Follow_Target_Bone`, `Position_Offset`, `X/Y/Z_Movement_Mode`, `X/Y/Z_Movement_Speed`, `Rotation_Speed`, `_fxAssetName`).
8. **Curve loop modes (`O`/`L`/`P`) and `;duration` suffix**: `fxspec.rs` ignored both loop mode and cycle duration on scalar, color, and vec3 curves, affecting animated lights, projectors, lightning, and particles.
9. **Missing `_FxSpec` node fields**:
   - `_fxEmitterList`: `_fxHowToStop` (`HIDE` vs `NORMAL`), `_fxParticleLifeSpanModifier`, `_fxTrailDecayModifier`, `_fxStartLocBone`.
   - `_fxLightningList`: `_fxUseAlphaBlend`, `_fxUseTextureHueing`, `_fxLightningDynamicColor`, `_fxLightningShape`, `_fxBloomMode`, `_fxTileTexture`, `_fxTextureTileDist`, `_fxCPointRecreateTime`, `_fxEnvelopeMinRadius`/`MaxRadius`.
   - `_fxProjectorList`: `_fxProjectionColorIntensity` (and `_layer1`), `_fxFadeIn`, `_fxAnimatedRotation` (and `_layer1`), `_fxProjectOnCaster`/`Target`/`Characters`.
   - `_fxLightList`: `_fxLightType` (`OMNI`/`SPOT`), `_fxInnerAngle`, `_fxOuterAngle`, `_fxFadeIn`/`Out`.
   - `_fxModelList`: `_fxHowToStartModel`/`StopModel`, `_fxFadeInCurve`/`OutCurve`, `_fxAmbientColor`.
   - `_fx3DSoundList`: `_fxAudioStartEvent`, `_fxAudioStopEvent`, comma-separated `Play,Stop` in `_fxResourceName`.
10. **Missing `.prt` properties**: `.UPivotOffset`/`.VPivotOffset`, `.StartFrame = -1` (random start frame), `.FrameMoveDirection` (`-1` reverse), `.AnimatedTintColor`, `.TrailColor1..4` (4-corner head/tail gradient), `.TrailLengthModifier`, `.SpecifyTrailTexturePerWeaponColor` + `.TrailTexture_*`, `.SoftParticle_Sharpness`, `.AlphaFalloff`/`.FarAlphaFalloff`.

---

## 7. Runtime Contracts and Format Details

### 7.1 Curves and Procedural Parameters

- **Interpolation modes**: `LINEAR`, `HOLD`, cubic inverted `EASE_IN` (`1 - (1 - t)^3`), cubic `EASE_OUT` (`t^3`), `SMOOTH` (`t^2 * (3 - 2t)`), cubic Bezier `TWIST`, inverted quadratic `SQUARE` (`1 - (1 - t)^2`), and quadratic `INV_SQUARE` (`t^2`).
- **2D emitter-by-particle curves**: `2[t_emit:[t_part:value:interp]...]` evaluates the inner particle-age curve at neighboring outer emitter-age slices and blends linearly between them.
- **Gaussian ranges**: `<min,max,mid,bias>` maps a uniform draw through a `0.5 * bias^5` shaping term and inverse normal CDF.
- **Procedural parameters**: `GaussianVectorParameter`, `PerlinParameter`, `TrigonometricParameter`, and `HsbPerlinColorParameter` evaluate time-varying scalars, vectors, and HSB colors.

### 7.2 Particle Physics, Collisions, and Emitter Shapes

- **Collision modes**: `COLLIDE_IGNORE`, `COLLIDE_BOUNCE`, `COLLIDE_STOP`, `COLLIDE_DIE`, and `COLLIDE_BOUNCEDIE` apply `0.5` restitution, `-0.15 m/s` rest threshold, and `-0.03 m` ground offset, with buoyancy folded into vertical acceleration.
- **Emitter shapes**: `POINT` respects `WithinRadius`, `CAPSULE` supports asymmetric `PosZRadius`/`NegZRadius` and `DomeAmount`, and `SPRAY` with `ShellThickness = 0.0` emits on the hollow cone surface.
- **Distance scaling and falloff**: `DistanceScaleAdjustment`, `DistanceRateAdjustment`, and `AlphaFalloff`/`FarAlphaFalloff` evaluate camera distance (using planar distance when `OrientationAxis = XYZ`).

### 7.3 Stateful Lightning, 3D Trails, and Followers

- **Lightning**: Control points are allocated at `CPointSpacing`, aborting when arc length is below `0.01 m`. Living control points travel along the arc, rise in world Y, rotate, blend by tension, and tessellate with Catmull-Rom splines while scrolling UVs by `-dt * UVScrollRate`.
- **3D trails**: Primary and secondary ribbons use full 3D `TrailVertex1`/`TrailVertex2` endpoints and four-corner head/tail vertex colors (`TrailColor1..4`).
- **Followers**: Per-axis movement supports `Off`, `Snap`, `VelocityFollow`, and `OffsetFollow` with shortest-angle clamping (`atan2(sin, cos)`) and optional velocity curves.

### 7.4 Shaders, Projectors, Placed Lights, and Post-Process

- **Bloom modes**: All six `BloomMode` levels (`NONE`, `LOW`, `MEDIUM`, `HIGH`, `GLOWONLY`, `FULLBASE_MEDIUM`) map to calibrated base and bloom weights, folding `0.25 * bloom` into base when bloom is disabled.
- **Particles and blasters**: Soft particles support four-stop hue ramps with authored stop positions, `Texture2AnimBlend`, radial `NormalCurvature` ramp shading (`NdotL * 0.484375 + 0.5`), lit RGB discard below `0.0078125`, and `0.75` additive fog attenuation.
- **Projectors**: Dual-layer projectors support `ADD`, `ALPHABLEND`, and `MULT` on `_layer1`, per-frame `_layer1` UV scrolling, separate view Fresnel and surface-normal falloff, `IgnoreExternalProjectors`, and surface masks.
- **Projectors for the caster alone**: A projector with `_fxProjectOnCaster` and no flag for objects, terrain or characters paints every piece of the caster's body through its own box, whatever node it hangs from. Projectors with only `_fxProjectOnTarget` are not drawn yet.
- **Placed `.lit` lights**: All 24 primary `.lit` properties (`LightType`, `Color`, `Range`, `Intensity`, `InnerAngle`, `OuterAngle`, `RampMap`, `IlluminationMap`, `Falloff`, `RestrictToRoom`, `Reflect`, `Do*` flags, `CastsShadows`, `ShadowAngle` clamped `[0.7853982, 1.5707964]`, `ShadowDeadZone >= 0.01`, `ShadowDepthBiasModifier`, `CubeShadows`, and `SourceOffset`) dispatch `OMNI` lights as point lights and `SPOT`/`PROJECTED` lights as spotlights.
- **Overlays and post-process**: Live depth-tested distortion refracts the screen-space transmission back-buffer; `PostAccumBlend` renders a decaying multi-tap motion-trail overlay; `Hologram` evaluates a three-stop `projectorHue0/1/3` luminance ramp; `ForceGhost` binds the gloss map with a configurable Gaussian kernel; and `MainCamera` runs explicit `DepthPrepass`, `DepthOfField`, cinematic lighting overrides, and colorblind Daltonization.

### 7.5 Camera Shake, Audio Side Effects, and `SCPT` Containers

- **Camera shake**: Supports continuous 3D random-jitter linear decay and frequency-stepped 2D target interpolation in HeroEngine 10-meter `Magnitude` units, scoped by `Actor` (`Global`, `Caster`, `Target`).
- **Audio**: `_fx3DSoundList`, `_fxSoundList`, `PlaySound` (`@audio`, `@audiostartdelay`), `PlayGrunt` (`Actor`, `AlwaysPlaySound`), and `PlayBark` (`ConversationFQN`, `ConversationLine`, `BarkBroadcastFilter`) support delayed start, live per-frame 3D distance and `_fxVolumeOutsideCones` attenuation, and stop-event-driven `_fxFadeOutLength` ramp-down.
- **`SCPT` containers**: `fmt_swtor::scpt` and `tor scpt` decode the 37-byte header, XOR payload stream `(0x43 + i * 0x0b) & 0xff`, big-endian varint string pool, 32-bit uppercase FNV-1a function hashes, 64-bit GOM IDs, and AOT code section metadata.

### 7.6 Where the Impact of a Hit Plays

- **SWTOR**: Nearly every impact of a melee hit or a blaster hit is attached to a fixed point in the target's chest, the bone `vfx_aim01`. The impact plays there wherever the weapon struck.
- **OpenHero differs on purpose**: The impact plays on the skin that the blade or the bolt touched. It is turned the way the skin faces there, and it follows the joint under that skin. It does so with every setting, because it moves SWTOR's own effect and adds none.
- **Blades**: The contact is the skin that the blade passes through at the moment the clip lands its blow. A blade that misses is slid onto the target, because a melee attack also lands from about 4 m. If that fails too, the strike goes level toward the middle of the body at the blade's height.
- **Bolts**: The contact is the first skin on the last 6 m of the bolt's flight. A shot along the crosshair keeps the place that the crosshair chose.
- **Impacts that stay at the bone of their file**: These are blocked, parried and deflected blows, Force powers, areas, damage over time, lasting effects, effects on the head or on a limb, and projectors that paint a whole body.
- **Cost**: Each mesh is turned into a few thousand surface points once, when it is hit for the first time. Every later hit searches these points, and all effects of one hit share one search.
