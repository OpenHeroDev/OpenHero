# Billboard particles

This document describes how SWTOR's client runs a particle emitter node and draws its billboard particles. It is a functional description of observable behaviour. It is written for OpenHero's `fmt_swtor::fxparticle` and `viewer_bodies::fx::particle_sim`.

Distances in particle files are in effect units. One effect unit is 10 world metres.

## 1. Particle files

An emitter node's resource is a particle file. A particle file is one of these types: `BASIC_EMITTER`, `DUMMY_EMITTER`, `BILLBOARD_POINT`, `RAIN_EMITTER`, `PLANT_EMITTER`, `GRANNY`, `EMITTER_MAP` or `FXSPEC`.

A `BASIC_EMITTER` file controls emission. It sets when particles are born, how many are born, and where. Its `EmitSpec` names a second file, which describes each particle. A `BILLBOARD_POINT` file describes a camera-facing quad particle. Its properties set how long the particle lives, how it moves and how it looks.

Each property is stored as a string, and it builds a parameter object of the kind described in `FX-LIGHTNING-SPEC.md` section 1. A vector property is either `(x,y,z)`, where each axis is a number or a `<min,max,spread,bias>` range, or a keyed vector curve `[t:(x,y,z):interp]...`. A two-stage colour curve (`2[...]`) reads as a plain colour curve, as it does for lightning.

A noise parameter `P(octaves)<min,max,A(s),B(s),C(s),start>` drives each axis either by time or by the world position. The letter `T` means time, and `X`, `Y` or `Z` means that axis of the world position. A sine parameter `~SINE(min,max,off,amp,frq,cyc,pha)` returns `clamp(sin(angle) * amp + off, min, max)`, where `angle = t * frq * 2π / cyc + pha` (the division happens only when `cyc` is not 0).

### Defaults

A property the file leaves out takes these values:

- `UpdateRate` is `NORMAL`. The names map to step lengths in seconds: `LOW` is 0.1, `LOWNORMAL` is 1/17.5, `NORMAL` is 0.04 and `HIGH` is 1/60. Any other name is 0.04.
- `NumberToEmit` is 1, and `MaxActiveEmissions` is 1000.
- `SourceBlend` is `D3DBLEND_SRCALPHA`, and `DestBlend` is `D3DBLEND_ONE`.
- `BloomMode` is `MEDIUM`.
- `ResizeEachUpdate`, `ScaleEachUpdate` and `BackFace` are true.
- `OrientationAxis` is `NONE`, `CollisionResponse` is `COLLIDE_IGNORE`, and `EmitterShape` is `Point`.
- `DistanceScaleAdjustment`, `DistanceRateAdjustment` and `DepthBias` are 1.
- `RowSize` and `ColumnSize` are 1.

## 2. The emitter step

The emitter keeps a time store. Each frame, it adds the frame time to the store. The step length is the larger of the frame time and `UpdateRate`.

If the emitter has already emitted once and the step is longer than the store, the frame does nothing. Otherwise the emitter rewinds its clock by the stored time. On its first frame it emits once and sets its next emission time to the clock plus the emission interval. Then, while the store holds at least one step, it moves every particle by one step, emits, advances its clock by one step, and takes one step out of the store.

### Emission interval

The interval is `EmitFrequency` read at the emitter's age. A missing `EmitFrequency` gives an interval of 0, so the emitter emits on every step.

When `MaxDistanceFromCamera` is not 0 and the camera is farther than `MinDistanceFromCamera`, the interval is divided by `max(1e-30, 1 + (DistanceRateAdjustment - 1) * u²)`, where `u = (d - min) / (max - min)` and `d` is the camera distance.

### One emission

After the first emission, the emitter emits only when its clock has reached the next emission time. It then sets the next time to the clock plus a new interval.

The number of particles is `NumberToEmit`, limited to 50. It is at least 1 unless `SubFrameParticleDistribution` is set, in which case it may be 0.

When `MinParticlesPerMeter` is above 0, the emitter keeps a carry. Each emission adds the distance in metres that the emitter moved since its last recorded position, limited to `50 / MinParticlesPerMeter`. The emission makes at least `carry * MinParticlesPerMeter` particles, and it takes `count / MinParticlesPerMeter` back out of the carry. On the first emission the carry is cleared and at most 1 particle comes from it.

`MaxActiveEmissions` limits the number of live particles. The value 0 means no limit.

After the emission, when `SubFrameParticleDistribution` or `MinParticlesPerMeter` is set, the emitter records its current position.

## 3. A new particle

The emitter's shape gives a birth offset and a birth velocity in the emitter's frame. The shapes are:

- `Point`. The offset on each axis is `(random - 0.5) * EmitterRadius`. The velocity is the offset direction times `InitialParticleVelocity`. A zero offset uses a random direction.
- `Box`. The offset on each axis is `(random - 0.5) * BoxSize`, with `BoxSize` defaulting to `(1,1,1)`. A `ShellThickness` below 1 keeps the point in the outer band of the box.
- `Ellipsoid`. The offset is a random direction times `1 - random * ShellThickness`, scaled by `EllipsoidRadii`. The velocity points outward.
- `Capsule` and `Cylinder`. The offset is on a ring of `CapsuleRadius`, at a random height across `Height`.
- `Spray`. The velocity leaves at the polar angle `(1 - random * ShellThickness) * SprayAngle` and a random azimuth.

The particle file's `Trajectory` is read directly at the game clock and becomes the starting velocity. The shape velocity is added to it.

When `LinkChildren` is set on the emitter, the particle lives in the emitter's frame. Its position is the raw offset, and its velocity is not rotated. Otherwise the particle lives in the world. Its position is the emitter position plus the rotated offset, and its velocity is rotated by the emitter. With `SubFrameParticleDistribution` and more than one particle, particle `i` of `n` starts between the emitter's recorded and current positions, at `f = (i + 1) / n` of the way back.

The lifespan is `LifeSpan` read at time 0, times the node's `_fxParticleLifeSpanModifier`. The starting rotation is `InitialRotation2D` in degrees. It is read from the emitter's file, not from the particle's, at the emitter's age over the `LifeSpan` in the emitter's file. 4,281 emitter files that name a particle file set it. 99 billboard particle files set it too, and that value has no effect when an emitter names the file.

A flipbook particle (`RowSize` or `ColumnSize` above 1) starts on `StartFrame`. A negative `StartFrame` picks a random frame. The start frame is limited to the last frame.

## 4. Moving a particle

On each step, in this order:

1. A particle dies when its age passes its lifespan. A lifespan of 0 never ends.
2. A particle dies when it is farther from the camera than `MaxDistanceFromCamera`, or closer than `MinDistanceFromCamera`. A `MaxDistanceFromCamera` of 0 uses 20 effect units (200 metres).
3. The rotation grows by `DeltaRotation2D` times the step, in radians per second. A range value is drawn once per particle. A curve is read over the particle's life.
4. `f = 1 - Drag`. When `f` is 0 the particle does not move.
5. The buoyancy speed grows by `(1 - Buoyancy) * -0.5 * step`. A missing `Buoyancy` reads 0, so an unset particle falls.
6. When the emitter's `AttractorStrength` is not 0, the velocity grows by `strength / max(1e-5, |A - p|²) * (A - p) * step`. `A` is `AttractorPosition` in the emitter's frame.
7. The move is `(velocity + Motion) * step * f`, plus the buoyancy speed times `step * f` upward.
8. With `CollideWithAttractor`, the particle dies when it ends within 0.1 units of the attractor, or when the attractor lies within the first tenth of the move.

Drag, Buoyancy and Motion are read over the particle's life.

## 5. Drawing a particle

- **Size.** `Size2D` read over the particle's life. A missing size is 0.01, a size below 1e-5 is 0, and a size above 1000 is 1. Without `ResizeEachUpdate` the first value is kept.
- **Scale.** `XScale2D` and `YScale2D`. When either is missing, the scale is `(1, 1)`. When both are constant values, one draw is shared by every particle of the file.
- **Distance scale.** It starts at 1. When `MaxDistanceFromCamera` is above 0, a particle beyond it gets 0, and a particle past `max(ScaleClampDistance, MinDistanceFromCamera)` gets `1 + (DistanceScaleAdjustment - 1) * u²`. Closer than `ScaleClampDistance`, the scale is at most `d / ScaleClampDistance`.
- **Quad.** The half-width is `Size2D * XScale2D * distance scale * emitter scale`, and the half-height uses `YScale2D`. The corners are the centre plus `side * half-width * (±1 - UPivotOffset)` plus `up * half-height * (±1 - VPivotOffset)`.
- **Facing.** `XYZ` faces the camera. `NONE` uses the emitter's own axes, and `LieFlat` lays the quad on the emitter's horizontal plane. `X`, `Y`, and `Z` keep the quad's up direction on that emitter axis.
- **Rotation.** The quad turns by the particle's rotation around the direction that it faces. A positive angle moves the top of the quad towards its right side, which is clockwise on the screen.
- **Alignment to the motion.** With `AlignToTrajectory`, the particle's rotation is replaced on every step by the angle of its motion on the screen, measured from the screen's up direction. The quad's up direction then lies along the motion. `YScale2D` is therefore the length of a spark along its path, and `XScale2D` is its width. The motion is the particle's velocity plus its buoyancy speed. `InitialRotation2D` and `DeltaRotation2D` have no effect on such a particle. A particle that does not move on the screen keeps its last angle. OpenHero measures the motion along the camera's own axes and leaves the perspective out, so a spark that flies toward the camera near the edge of the screen can be turned a little differently.
- **Colour.** `DiffuseColor` read over the particle's life. Unless `Fast` is set, alpha is multiplied by the distance fade, and the particle is skipped when the fade or the faded alpha is at most 0.001. The colour is then multiplied by the node's `_fxTintColor`. Each channel becomes a byte: 1 or more gives 255, 0 or less gives 0, and anything between is rounded.
- **Distance fade.** It starts at 1. With `FarAlphaFalloff` above 0 and below `MaxDistanceFromCamera`, it falls linearly to 0 over the last `FarAlphaFalloff` units. With `AlphaFalloff` above 0, it rises from 0 at `MinDistanceFromCamera` to 1 at `MinDistanceFromCamera + AlphaFalloff`.
- **Flipbook.** With `AnimationSpeed` above 0, the frame advances once every `AnimationSpeed` seconds. The next frame is the current frame plus `FrameMoveDirection`, wrapping around. A direction of 0 picks a random different frame. `RowSize` frames run across the texture and `ColumnSize` frames run down it.
- **Material.** `DestBlend` of `D3DBLEND_ONE` adds, and other values blend by alpha. `UseParticleHueing` maps the texture through `ParticleHueColors` using the hue stops of `FX-LIGHTNING-SPEC.md` section 5. `BloomMode` sets the bloom weight.
- **Alpha erosion.** When `AlphaRefUsesEmitterLifeSpan` is set, the `AlphaTestReference` curve reads over the emitter's `LifeSpan` evaluated at `(0, 0, 0)` with seed `0`. It does not use the particle's lifespan or the emitter group's timeout.

## 6. Which emitters make particles

- An emitter makes particles only when its file names a particle file in `EmitSpec`, and that file has a `LifeSpan`. The particle file's type picks what each particle is. `BILLBOARD_POINT` makes a camera-facing quad, `GRANNY` makes a model and `FXSPEC` starts a nested effect.
- Any other emitter makes no particles. This covers every `DUMMY_EMITTER` (none of the 325 shipped dummy files names an `EmitSpec`), an emitter file with no `EmitSpec`, and a particle file of another type. The emitter's node is still placed, so other nodes can attach to it or move it.

## 7. Model and nested-effect particles

- A `GRANNY` particle draws the model in `GrannyFileName`. Its scale is `Scale3D` times `UniformScale3D`. A value parameter is read once when the particle is born, and a curve is read again every frame over the particle's life. The result is multiplied by the distance scale.
- The model's starting rotation is `InitialRotation3D`, in degrees. `OrientationAxis` then adds a random turn of up to a full circle: `NONE` turns all three axes, `X`, `Y` or `Z` turns that one axis, and `XYZ` adds nothing. `LieFlat` skips the rotation.
- The model spins by `DeltaRotation3D`, in radians per second. A value parameter is read once, and a curve is read at the particle's age.
- The rotation is applied as yaw about Y, then pitch about X, then roll about Z.
- The model's colour is `DiffuseColor` read over the particle's life. Its alpha is multiplied by the distance fade, and the particle is skipped when the result is below 0.
- The blend pair picks the model's blend. `ONE` and `ZERO` draw opaque. `ONE` and `ONE`, or `SRCALPHA` and `ONE`, add. `SRCALPHA` and `INVSRCALPHA` blend by alpha. Any other pair draws opaque.
- An `FXSPEC` particle starts the effect named in `EmitFXSpec` when it is born, at the emitter's node plus the particle's offset. The effect does not follow the particle. When the particle dies, the effect is stopped.

- Only model particles read `InitialRotation3D`. SWTOR ignores it on a billboard, such as a spark.

### The colour of a weapon

- An emitter with `_fxUseHue` takes the gradient of the weapon's colour from `fxhuecolors.tbl`. The gradient replaces the `ParticleHueColors` of the particle file, even when the file has its own. The bolts and muzzle flashes of blasters have grey colours in their files, so they are white without a weapon colour.
- The colour comes from the item. The order is the item's own colour, its older colour number, the default colour of its row in the weapon appearance table, and the default colour of its appearance. Most guns come out as `ORANGE`.
- An appearance script passes the colour to an effect with a weapon binding or a hue parameter. A command without either gets no colour. OpenHero then keeps the colours of the particle file. What SWTOR draws there is not known.
- OpenHero gives a character one gun colour. The off-hand gun's colour counts only when the main gun has none.

### The sparks of blaster impacts

SWTOR plays the same sparks on every surface and body, and they always fly straight up in the world. OpenHero differs on purpose in two ways.

- **Only metal gives off sparks.** A bolt that hits anything else still shows its flash, plays its sound and leaves its mark. SWTOR's material files do not name a kind of surface, so OpenHero goes by the words in the material's name. A name with a metal in it, such as `metal`, `steel`, `pipe` or `grate`, gives off sparks. A name with a soft or dull thing in it, such as `rug`, `tree`, `rock`, `concrete`, `glass` or `screen`, does not. After that, a name with something usually made of metal, such as `crate`, `door`, `droid` or `scaffold`, does. Every other name and all terrain give off none. The full lists are in `crates/swtor_world/src/sparks.rs`.
- **A body gives off sparks when it sounds like metal.** This is the rule that picks the sound of the impact. A lightsaber that turns a shot away always gives off sparks. Grenades, darts and missiles keep the sparks of their own effects.
- **The sparks bounce.** They fly off the surface, lean the way the shot would bounce, and turn up to 35 degrees away from that at random. On a body they fly back towards the shooter with the same spread.

## 8. Trails

- A particle file with `DoTrail` gives each particle a trail. With `DoSecondaryTrail` it gives a second trail that uses `SecondaryTrailVertex1` and `SecondaryTrailVertex2`.
- A trail is a strip of point pairs. Every `TrailAddRate` seconds (every frame when it is 0), the trail reads `TrailVertex1` and `TrailVertex2` over the particle's life and places them in the trail's frame as a new pair. A pair that repeats the last one is skipped.
- The trail's frame has its origin at the particle. Without `DoSecondaryTrail`, its axes are the emitter node's axes. With `DoSecondaryTrail`, the axes follow the particle's motion. Z points along the motion, X is Z crossed with world up and normalised, and Y is X crossed with Z. When the particle has not moved, the trail keeps its last direction, and then uses the particle's velocity.
- A sharp turn is smoothed. When the step to the last pair and the step to the new pair are both longer than 0.05 units, and the cosine of the angle between them is at most 0.996, the trail adds one pair for every 5 degrees of turn along a cubic Hermite curve.
- A trail keeps at most 100 pairs.
- The decay is `TrailDecay`, read over the particle's life, times the emitter's `_fxTrailDecayModifier`. The oldest pair is dropped while it and the next pair are both older than the decay.
- When the particle dies, the trail stays behind. A trail with a decay of 0 or less goes at once. Otherwise it fades out over 1.5 seconds, and it goes sooner if fewer than two pairs remain.
- **Colour.** `TrailColor1` to `TrailColor4`, `TrailLengthModifier` and `AnimatedTintColor` are read at the trail's age over the particle's life. Missing colours are white, and a missing length modifier is 1. During the trail's first decay, the length modifier is scaled down by its age divided by the decay. Each colour is multiplied by `AnimatedTintColor` and by the node's tint. A detached trail's colours are multiplied by 1 minus the time since the particle died divided by 1.5.
- Each pair's fade is its age divided by the decay and by the length modifier, capped at 1. The first edge's colour runs from `TrailColor3` at fade 0 to `TrailColor1` at fade 1. The second edge's colour runs from `TrailColor4` to `TrailColor2`. So colours 3 and 4 are the new end of the trail and colours 1 and 2 are the old end.
- The texture's U coordinate is 1 minus the fade, without the cap. The first edge has V 0 and the second edge has V 1.
- While the particle lives, the strip ends with a pair at the particle's current points, coloured `TrailColor3` and `TrailColor4` with U 1.
- `TrailTexture` is the trail's texture. With `SpecifyTrailTexturePerWeaponColor`, the texture named for the caster's lightsaber colour (`TrailTexture_Red` and the others) is used when there is one.

## 8a. Run-up

- An emitter runs up when `RunUp` is true or `RunUpCycles` is above 0. The cycle count has no other effect.
- Run-up happens once, before the emitter's first frame. The emitter is stepped through one particle lifespan, read from its particle file at age 0 and capped at 60 seconds. Nothing happens when that lifespan is 0.
- The step is the longer of 1% of the span and the emitter's emit interval at the start. The last step is cut so that the run-up ends exactly at the emitter's start time.
- OpenHero raises no death effects for particles that die during run-up. This is inferred, because the client code for it was not read.
- The client also skips run-up outside normal play. OpenHero does not model that state.

## 9. Implementation status and known gaps

Several features listed as gaps in earlier revisions are now implemented in `viewer_bodies::fx::particle_sim`:

- `EmitFXSpec` nested effects spawn when the particle is born and stop when the particle dies.
- `EmitAtDeathSpec` death bursts spawn one-shot child emitters at the particle's death position and surface normal.
- `DoChildEmitter` child emitters follow each living particle, stop when the parent particle dies, and despawn their anchor node when the child emitter finishes.
- `RunUp` and `RunUpCycles` pre-warm emitters synchronously at spawn.
- `UseChaseTarget` steers living particles toward the effect's target.
- Terrain floor collision (`COLLIDE_DIE`, `COLLIDE_STOP`, `COLLIDE_BOUNCE`, and `COLLIDE_BOUNCEDIE`) queries world terrain height and applies client bounce, rest, and death rules.
- `AlignToTrajectory` orients both billboard quads and `GRANNY` model particles along velocity.
- `LinkToCamera`, `AlignToNormal`, `TextureName2` masks and alpha erosion, `AlphaRefUsesEmitterLifeSpan`, `UseLighting` directional ramps, and `SpecifyTexturePerWeaponColor` weapon textures are implemented.
- Planar `AlphaFalloff` measures distance to the emitter's plane for emitter-aligned particles (`OrientationAxis::NONE`).

These gaps remain open:

- OpenHero turns a billboard by a positive rotation counterclockwise on the screen, and SWTOR turns it clockwise.
- Trail draws force `(D3DBLEND_SRCALPHA, D3DBLEND_ONE)` (`(5, 2)`) instead of reading a separate client trail material. The client's trail material was not read.
- OpenHero shares trail colour curves across trails using stack-local `[lo, hi]` ranges (`read_ranged`) rather than giving each trail its own curve copy. A colour with a random range still picks the same value for every trail.
- The Hermite tangents for trail smoothing are OpenHero's own choice.
- 43 colours with a range in one channel and 14 four-field noise strings in the shipped files do not parse.
- The Perlin noise evaluation function is OpenHero's own, not the client's.
- A node whose emitter file names no particle file turns by that file's `DeltaRotation3D`, in radians per second around its own axes. 129 such files set it: 83 `DUMMY_EMITTER` files and 46 `BASIC_EMITTER` files. One of them is the node of the standard blaster bolt, which turns at 60 radians per second around the bolt's length. That the unit is the same as for a model particle is inferred. The templates whose file name starts with `fxtemplate_dummy` are not read, so a turn in one of them is not applied.
