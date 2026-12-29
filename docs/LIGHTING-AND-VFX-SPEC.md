# Lighting and Combat Visual Effects Specification

This specification describes the observable file formats, shader contracts, rendering stages, and combat visual-effects budgeting behavior that OpenHero implements to match Star Wars: The Old Republic. Its machine-readable companion lives in `lighting-vfx-spec.json`.

## Placed Room Light Properties

Every `\engine\light.lit` placement inside `room.dat` carries 32-bit binary property identifiers. The table below lists all 24 primary lighting properties, their types, and their runtime clamp bounds.

| Property ID (Hex) | Property ID (u32) | Name | Value Type | Runtime Clamp and Behavior |
| --- | --- | --- | --- | --- |
| `0x36a29a30` | `916625968` | `LightType` | Enum | Selects directional, omni, spot, or projected light type. |
| `0xa67ae663` | `2793072227` | `Color` | `vec4` RGBA | Linear RGBA light colour. |
| `0x16e929fd` | `384379389` | `Range` | Decimal string or `f32` | Light influence radius. |
| `0xbc68cff3` | `3160985587` | `Intensity` | Decimal string | Light intensity multiplier. |
| `0xcf95209d` | `3482656925` | `InnerAngle` | `f32` radians | Spotlight inner cone half-angle. |
| `0x8fbc0a98` | `2411465368` | `OuterAngle` | `f32` radians | Spotlight outer cone half-angle. |
| `0x429c878a` | `1117554570` | `RampMap` | Texture path | Attenuation ramp texture. |
| `0x6c84a1cd` | `1820631501` | `IlluminationMap` | Texture path | Projected lens or gobo texture. |
| `0x3b92d7b4` | `999479220` | `Falloff` | String | Distance falloff mode or curve. |
| `0x279a7732` | `664434482` | `RestrictToRoom` | `bool` | Confines light contribution to its owning room. |
| `0x01cdb4fd` | `30258429` | `Reflect` | `bool` | Enables specular reflection contribution. |
| `0x26794861` | `645482593` | `DoBump` | `bool` | Enables normal-mapped lighting. |
| `0x3ee0998e` | `1054906766` | `DoSpecular` | `bool` | Enables specular highlights. |
| `0xc5b29609` | `3316815369` | `DoHeightmaps` | `bool` | Allows the light to illuminate terrain heightmaps. |
| `0x925224ae` | `2454856878` | `DoGranny` | `bool` | Allows the light to illuminate static world models. |
| `0x0d59b255` | `223982165` | `DoCharacters` | `bool` | Allows the light to illuminate characters. |
| `0x3902c81a` | `956483610` | `DoSpeedTree` | `bool` | Allows the light to illuminate trees and foliage. |
| `0xb37cb64c` | `3011294796` | `DoWater` | `bool` | Allows the light to illuminate water surfaces. |
| `0xdbcfd77f` | `3687831423` | `CastsShadows` | `bool` | Enables per-lamp shadow casting. |
| `0xea6e4f13` | `3933097747` | `ShadowAngle` | `f32` radians | Clamped to `0.7853982` through `1.5707964` (45 to 90 degrees). |
| `0x1be9d670` | `468309616` | `ShadowDeadZone` | `f32` | Clamped to a minimum of `0.01`. |
| `0x00e272d3` | `14840531` | `ShadowDepthBiasModifier` | `f32` | Per-lamp shadow depth bias adjustment. |
| `0x373e229e` | `926818974` | `CubeShadows` | `bool` | Disabled at runtime; omnidirectional cube shadows are inactive. |
| `0x6cb280ce` | `1823637710` | `SourceOffset` | `f32` | Offsets the effective light origin along its aim axis. |

Three auxiliary property identifiers also appear in `room.dat` light records: `0xb4375ba7` is an ignored float field, `0x71a31565` stores a 3-bit unsigned integer flag, and `0x94ee4662` acts as a secondary color alias.

### LightType Enum Values

The `LightType` property (`0x36a29a30`) encodes one of seven sequential integer values.

| Integer Value | Enum Name |
| --- | --- |
| `0` | `HSLEnumUndefined` |
| `1` | `DIRECTIONAL` |
| `2` | `OMNI` |
| `3` | `SPOT` |
| `4` | `PROJECTED` |
| `5` | `UNKNOWN` |
| `6` | `END_VALUE` |

## Environment Lighting Models and Budgets

Area lighting profiles support three static lighting models (`ambient_diffuse`, `three_point`, and `textured`) and two dynamic lighting models (`ambient_diffuse` and `three_point`). Profile properties use seven value types: boolean, float, color, string, color list, float timeline, and color timeline. Spatial environment regions blend smoothly over the active room profile using a percentage override weight.

Room visibility uses a portal-and-cell graph linking rooms through `\engine\portal.p` doorway portals and room bounds. Active lights and shadows are capped by the configuration keys `StaticLightsLimit`, `StaticLightsCompareValueLimit`, `DynamicLightsLimit`, `DynamicLightsCompareValueLimit`, `ShadowLimit`, `Graphics_ShadowQuality`, `Graphics_ShadowMapCascades`, `Graphics_ShadowMapResolution`, `ShadowMapCameraDepth`, `ShadowMapCameraDistance`, `Graphics_Bloom`, and `Graphics_SSAO`. Directional shadows support up to 8 cascades.

OpenHero keeps the lighting of the room the player is in until the player walks through a doorway. Two cases need more than that, and both rules are inferences. A jump of more than 20 metres counts as a new place, so the old room is forgotten. An outdoor room also lets go when the player stands at least 0.5 metres inside an indoor room that no doorway joins to it. Ajunta Pall's tomb on Korriban needs the second rule, because the bounds of the outdoor room cover the whole tomb.

## Forward Rendering Stage Order

The rendering pipeline uses a multi-pass forward architecture that stays identical across both DX9 and DX12 backends.

1. Depth prepass writing scene depth for SSAO and depth-tested soft particles.
2. Directional cascaded shadow maps (up to 8 cascades) and point or spot light shadow maps.
3. Skyscene pass.
4. Opaque geometry base pass with directional and environment lighting.
5. Additive per-light forward passes for omni, spot, and box-bounded room lights.
6. Surface decals and projected light or telegraph decals.
7. Alpha-masked and lit transparent surfaces.
8. Distance-sorted unlit transparency, particles, trails, lightning strips, and blaster bolts.
9. Screen distortion and hologram or Force ghost character overlays.
10. SSAO evaluation and blur.
11. Multi-tap bloom blur and bloom composite with integrated FXAA.
12. Color lookup table remap, depth of field, and optional colorblind post-processing.

## Shader Bundle Format and Parameter Contracts

Compiled shaders are packaged in `shaders/shaders.bin`. The file starts with a 16-byte header (`version = 5`, `entry_count = 642`), followed by 642 fixed-size 192-byte index entries (`effect_name[75]`, `permutation_name[75]`, 2 padding bytes, and ten 32-bit metadata integers where field 8 records the shader blob byte size). Compiled Shader Model 3.0 vertex and pixel shader blobs with constant tables follow sequentially after the index table.

The key shader parameter contracts are summarized below and listed in full inside `lighting-vfx-spec.json` alongside all 69 runtime material definitions.

- **World surfaces (`Uber`).** Reads fog parameters (`FogColor0`, `FogColorRange`, `FogColorSky`, `IsTwoColorFog`, `FogParams0`, `FogParams1`), shadow toggles (`SampleShadows`, `DisableSelfShadowing`), alpha cutoff (`AlphaRef`, `DiffuseTextureAlphaMax`), and bloom mask control (`alphaAsBloomAmount`).
- **Bloom and anti-aliasing (`BloomBlurPass`, `BloomComposite`).** `BloomBlurPass` applies `filterTaps` to the scene buffer, and `BloomComposite` combines the bloom buffers with `bloomParams`, `screenSize`, `renderTargetSize`, and FXAA thresholds (`fxaaQualitySubpix`, `fxaaQualityEdgeThreshold`, `fxaaQualityEdgeThresholdMin`).
- **Particles (`Particle`, `ParticleHue`, `ParticleSecondTexture`).** Sample `diffuseMapSampler` and `zPrePassDepthTextureSampler` using `SoftParticleParams`, `bloomMaterialParams`, fog parameters, 3-to-4-stop hue ramps (`ParticleHue0` through `ParticleHue3` evaluated from luminance with `0.33`, `0.34`, `0.33` RGB weights), alpha/luminance discard at `1/128` (`0.0078125`), far-distance soft-particle fade-out between 150 m and 190 m, and optional second-texture alpha erosion (`ParticleTexture2`, `ParticleParams0`).
- **Blaster bolts (`BlasterBolt`).** Uses a dedicated batched shader with a `0.0079` alpha-test cutoff, `(0.33, 0.34, 0.33)` luminance-driven three-stop hue ramp (`ParticleHue0` through `ParticleHue2`), `bloomMaterialParams`, fog parameters, and `diffuseMapSampler`.
- **Dual-layer and cylindrical ground projectors (`Projection_Dual_Planar_ADD`, `Projection_Dual_Planar_ALPHABLEND`, `Projection_Dual_Planar_MULT`, `Projection_Cylinder`).** Read `diffuseLightColor`, `projectTwoSided`, `projectorColor`, `projectorFalloff`, `projector2Falloff`, `projectorUVTileRate0`, `projectorUVTileRate1`, and per-layer three-stop hue ramps (`projectorHue0` through `projectorHue2` and `projector2Hue0` through `projector2Hue2`). Planar projectors feather the outer 25% of projector bounds via `saturate(abs(local_xyz) * -4.0 + 4.0)`, and each layer's alpha is its texture alpha times its colour alpha times that geometric weight, without the layer intensity. The additive variant sums the two weighted layers and clips on luminance below `1/128`. The alpha-blend variant draws layer 1 over layer 0 by layer 1's weighted alpha, in colour and in alpha, and clips on output alpha. The multiply variant multiplies the two weighted layers, alpha included, and clips on output alpha. Cylindrical projectors wrap horizontal U around the cylinder azimuth and apply radial plus height edge falloff. An additive projector draws with a source factor of one and a destination factor of one, so its shader alpha does not scale its colour; an alpha-blend projector uses source alpha and inverse source alpha instead.
- **Screen-space distortion (`Distortion`).** Samples a primary and optional secondary distortion map (`diffuseMapSampler`, `diffuseMap2Sampler`) scaled by `uvscale` and `DiffuseTextureAlphaMax` to perturb screen-space coordinates against the scene color and depth buffers.
- **Character overlays (`Holo`, `ForceGhost`).** `Holo` animates scanlines with `Clock` and `projectorHue0` through `projectorHue3`. `ForceGhost` applies `hologramConstants`, `ParticleHue0`, and Gaussian blur controls.

## Combat Visual Effects Execution and Budgeting

Ability appearance scripts trigger projectile lifecycle events (`OnProjectileCollide`, `OnProjectileNear`, and `OnProjectileTimeout`) tracked per combat transaction. Blaster bolts use a dedicated batched geometry path with reusable visual configurations instead of spawning separate generic particle emitters per shot.

Each `.fxspec` asset instantiates a timed graph of effect nodes covering group timers, particle emitters (`point`, `box`, `ellipsoid`, `capsule`, and `spray`), 3D effect models, dynamic lights, procedural lightning strips, surface projectors, audio cues, dynamic reparenting attachers, model alpha faders, transform and parabolic arc animators, and spring followers. Particle rendering batches work into five geometry types: billboards, 3D meshes, nested `.fxspec` spawns, trail ribbons (plus optional full-screen trail accumulation via `PostAccumBlend`), and lightning strips.

### Particle Runtime Evaluation Rules

- **Drag, buoyancy, trajectory, and attractors:** Each frame evaluates `drag_factor = 1.0 - Drag(age, lifespan)`; when `drag_factor` is zero, particle motion halts for that frame. Vertical buoyancy velocity integrates `buoyancy_vel += (1.0 - Buoyancy(age, lifespan)) * (-5.0) * dt` in meters per second squared (so `Buoyancy = 0.0` falls at `-5.0 m/s²`, `1.0` floats neutrally, and values above `1.0` rise). When an attractor is active, inverse-square acceleration adds `(AttractorStrength / max(1e-5, dist_sq)) * (attractor_pos - pos) * dt` to velocity. Per-frame `Trajectory(age, lifespan)` adds as a velocity offset so displacement is `delta_pos = (velocity + trajectory) * dt * drag_factor`, plus `delta_pos.y += buoyancy_vel * dt * drag_factor`.
- **Attractor arrival:** Particles targeting an attractor collide or terminate once squared distance drops below `1.0 m²` (`0.01` squared 10-meter units), or when swept-segment projection `t = dot(attractor - old_pos, new_pos - old_pos) / dot(new_pos - old_pos, new_pos - old_pos)` falls within `[0.0, 1.0]`.
- **Rotation, pivot offsets, and trajectory alignment:** `InitialRotation2D` is authored in degrees and converted to radians at spawn (`* PI / 180`), and `DeltaRotation2D` integrates in radians per second (`rotation += delta * dt`). Billboard quad corners apply `UPivotOffset` and `VPivotOffset` before rotation. When `AlignToTrajectory` is enabled, the particle projects both `position` and `position + velocity` through the camera view-projection matrix to derive the exact 2D screen-space velocity angle rather than using a fixed 3D axis roll.
- **Scale caching and distance scaling:** `Size2D`, `XScale2D`, and `YScale2D` are evaluated at `(age, lifespan)`. When `ScaleEachUpdate` or `ResizeEachUpdate` is false, random range values are cached at spawn so particle dimensions remain stable across frames. Distance-based scaling (`DistanceScaleAdjustment`, `ScaleClampDistance`) and alpha falloff (`MinDistanceFromCamera`, `MaxDistanceFromCamera`, `AlphaFalloff`, `FarAlphaFalloff`) modulate particle size and opacity by camera distance.
- **Transform arcs and dual-layer projectors:** Parabolic transform arcs split their duration into two equal halves meeting at `apex = ((start.x + end.x) * 0.5, (start.y + end.y) * 0.5 + |start.y - end.y| * 0.5 + arc_size, (start.z + end.z) * 0.5)`. Projectors support a primary layer plus an optional secondary layer (`_layer1`) with independent texture, color, intensity, hue ramp, UV scroll/tile rates, falloff angles, and Fresnel controls.

### Combat FX Relevance and Budget Controller

To keep frame rates steady during dense group combat, active effects are budgeted by a proportional-derivative (PD) feedback controller configured by `FxLimit` and `FxRelevance`.

1. **Per-frame threshold update.** Count currently active effects (`active_count`) and compute `error = 1.0 - (active_count / max_fx_limit)` and `delta_error = error - prev_error`. Compute `adjustment = (error * kp + delta_error * kd) * dt` (with default gains `kp = 0.025`, `kd = 0.01`, and `FxLimit` clamped between `5` and `50`), then update `threshold = clamp(threshold - adjustment, min_threshold, max_threshold)`. When active effects exceed `max_fx_limit`, `error` becomes negative and `threshold` rises smoothly to cull lower-priority effects without sudden pop-in.
2. **Per-effect relevance score.** For an effect at `fx_pos` with bounding radius `radius`, compute Euclidean distance `d` from the camera. Evaluate angular screen coverage `angular = min(1.0, (2.0 * radius) / (d * fov_scale))` and linear distance falloff `linear = 1.0 - (d / max_distance)`. The effect's relevance score is `max(angular, linear)`. Effects scoring below `threshold` are throttled or skipped.
3. **Quality tiers.** Five relevance tiers (`0` through `4`) configure the target limit, falloff distance, and threshold clamp: Tier `0` is unlimited, Tiers `1` and `2` use limit `5` / `50 m` / max threshold `0.10`, Tier `3` (default) uses limit `10` / `70 m` / max threshold `0.05`, and Tier `4` uses limit `25` / `100 m` / max threshold `0.02`. Tier `3` is the client's default. OpenHero starts at tier `4`.

## Emitter Shapes, Faders, Trails, and Hue Baking

1. **Hue ramp luminance baking.** CPU hue-ramp baking computes luminance as `0.33 * R + 0.34 * G + 0.33 * B` clamped to `[0.0, 1.0]` without an extra dark-pixel cutoff, matching the GPU particle and projector hue ramp shaders. Ground projector edge attenuation is performed exclusively in the projector shader rather than baked as a CPU radial vignette.
2. **Emitter shape spawning.**
   - `Point` samples `EmitterRadius` as a full axis span `[-0.5 * r, +0.5 * r]` per axis. If the resulting offset is non-zero, initial outward velocity uses `normalize(offset) * speed`; if the offset is zero, it draws a uniform random unit direction scaled by `speed`.
   - `Box` samples within `[-0.5 * r, +0.5 * r]` and restricts to the outer shell band `[1.0 - shell, 1.0]` on the faces when `shell < 1.0`.
   - `Ellipsoid`, `Cylinder`, and `Capsule` distribute particles across their respective analytic volumes or shells using `shell_thickness` and emit radially outward along the surface normal.
   - `Spray` emits within a cone of angle `spray_angle` using polar angle `theta = (1.0 - rand * shell_thickness) * spray_angle` and uniform azimuth `phi` in `[0, 2*PI)`.
3. **Transform and model faders.** Both 3D transform faders and model opacity faders advance over `repeat_count` cycles with optional alternating ping-pong reversal and per-axis easing curves. Absolute rotation faders wrap angular deltas across `+-360` degrees into `[-180, 180]` for shortest-angle interpolation.
4. **Ribbon trails and FX lights.** Ribbon trails interpolate vertex color linearly across `[0.0, 1.0]` remaining life from tail color to head color and scale alpha linearly by remaining life. FX lights convert decameter range (`range * 10.0`, kept at `0.01` meters or more, with no upper limit), allow zero intensity without a hard floor, and convert degree spot angles (`> PI/2`) to radians while keeping `inner <= outer - 0.01`.
