# Lightning node specification

This document describes how a SWTOR effect file's lightning node behaves, as observed from the client. It covers the node's properties, the parameter objects the properties become, the bolt simulation, the ribbon the bolt draws and the material it uses. OpenHero implements it in `fmt_swtor::fxparam`, `fmt_swtor::fxlightning` and `viewer_bodies::fx::lightning`.

All distances below are in effect file units. One effect unit is 10 metres in OpenHero's world.

## 1. Parameter objects

Every lightning property is stored as a string. The first character of the string decides what kind of parameter object the client builds from it.

- A string that starts with `[` builds a keyed time curve.
- A string that starts with `P` builds a Perlin noise parameter.
- A string that starts with `~` builds a sine parameter.
- Any other string builds a value parameter. A value parameter is a plain number, or a range written `<min,max,spread,bias>`.

A colour property follows the same rule. A `[` string builds a keyed colour curve. A `2[` string builds a two-stage colour curve. Any other string is a constant colour, written `#r,g,b,a` or `<r,g,b>`.

### 1.1 Value parameters

A value parameter with a range draws a new Gaussian sample every time it is read. When the minimum equals the maximum, it returns the minimum.

### 1.2 Keyed scalar curves

A keyed curve holds a list of keys, a play mode and an optional cycle length. The play mode is Once (`O`), Loop (`L`) or PingPong (`P`). The cycle length is the number after the `;`.

The curve also keeps a time range, from a low time to a high time. Both start at 0.

A direct read at time `t` works as follows:

1. The curve maps `t` into its range as `(t - low) / (high - low)`. When the low and high times are equal, the result is 1.
2. When the mapped time is 0 or less, the curve returns its first key's value.
3. When the mapped time is 1 or more, the curve returns its last key's value.
4. Otherwise the curve finds the last key at or before the mapped time and interpolates toward the next key with that key's interpolation mode. Before the first key it holds the first value. After the last key it holds the last value.

A direct read never wraps around. A looping curve therefore loops only when its range is set again before each read.

A ranged read takes a time, a start and a duration. It sets the range first and then does a direct read.

- In Once mode with no cycle, the range becomes the start to the start plus the duration.
- In Once mode with a cycle, the range becomes the start to the start plus the cycle, but only on the first ranged read. Later ranged reads keep that range. The time is capped at the range's end.
- In Loop and PingPong mode, the range becomes 0 to the period. The period is the cycle when there is one, otherwise the duration when it is above 0, otherwise 1. The time is wrapped into the period.
- In PingPong mode, a period whose number is even plays backwards. The first period is number 0, so it plays backwards.

### 1.3 Keyed colour curves

A keyed colour curve keeps a range the same way, but it reads differently outside its keys.

- When the low and high times are equal, the mapped time is 0, not 1.
- In Once mode, the mapped time is never below 0. When it is 1 or more, the curve returns its last colour if the last key sits exactly at 1. Otherwise it returns black with zero alpha.
- Before the first key, the colour fades in linearly from black with zero alpha at time 0.
- After the last key, the colour fades out to black with zero alpha at time 1, using the last key's interpolation mode.

### 1.4 Two-stage colour curves

A two-stage colour curve has outer keys, and each outer key holds its own inner colour curve. When a lightning node reads it with one time value, it acts as a plain keyed colour curve. Each outer key's colour is its inner curve read at time 0.

## 2. Lightning properties and defaults

A property that the file leaves out takes the client's default. A property that the file stores as an empty string has no parameter.

| Property | Default | Meaning |
| --- | --- | --- |
| `_fxEnvelopeMaxRadius` | 0.5 | The largest distance a control point moves away from the bolt's line. |
| `_fxEnvelopeMinRadius` | 0.1 | The smallest envelope size used for a short bolt. |
| `_fxEnvelopeLength` | 5 | The bolt length at which the envelope and the width reach full size. |
| `_fxEnvelopeShape` | `0` | A curve over the bolt's length that scales the envelope. |
| `_fxEnvelopeWidthAmt` | `1` | Scales the envelope sideways. |
| `_fxEnvelopeHeightAmt` | `1` | Scales the envelope upward. |
| `_fxEnvelopeDepthAmt` | `1` | Scales the envelope downward. |
| `_fxCPointTension` | 1 | How quickly a control point follows its target. |
| `_fxCPointSpacing` | `1` | The distance between new control points. |
| `_fxCPointRecreateTime` | `0` | Seconds until all control points are rebuilt. |
| `_fxCPointTravelDistPerSec` | `0` | How fast control points move along the bolt. |
| `_fxCPointRotateDegPerSec` | `0` | How fast control points turn around the bolt, in degrees per second. |
| `_fxCPointRisePerSec` | `0` | How fast control points rise. |
| `_fxCPointSimulationInfluence` | `1` | A curve over the bolt's length that weights the rise and the tension. |
| `_fxLightningMaxWidth` | 0.05 | The ribbon's full width. |
| `_fxLightningMinWidth` | 0.025 | The smallest width used for a short bolt. |
| `_fxTessellationDist` | 0.1 | The spline step length. |
| `_fxLightningShape` | `1` | A curve over the bolt's length that scales the width. |
| `_fxLightningRandomWidthPercent` | `0` | How much the width varies at random. |
| `_fxTextureTileDist` | 1 | The ribbon length that one copy of the texture covers. |
| `_fxUVScrollRate` | `0` | How fast the texture scrolls along the bolt. |
| `_fxTextureAnimationTimer` | `0` | Seconds until a new quarter of the texture is picked. |
| `_fxLightningLengthColor` | `<1,1,1>` | The colour along the bolt. |
| `_fxLightningLengthColorRampStart` | `0` | Shifts the length colour along the bolt over time. |
| `_fxLightningLengthColorRange` | `1` | Stretches the length colour along the bolt. |
| `_fxLightningDynamicColor` | `<1,1,1>` | A colour over time that multiplies the whole bolt. |
| `_fxBloomMode` | HIGH | The bloom strength. |
| `_fxEvalCPointRotatePerFrame` | true | Reads the rotation speed every frame. |
| `_fxEvalLightningRandomWidthPerFrame` | true | Draws a new random width every frame. |
| `_fxTileTexture` | true | Repeats the texture along the bolt. |
| `_fxEvalUVScrollRatePerFrame` | true | Reads the scroll speed every frame. |
| `_fxRandomInitialUV` | true | Starts the texture at a random place. |
| `_fxAnimateTexture` | false | Picks one quarter of the texture at a time. |
| `_fxResetDynamicColorAtCPointRegenerate` | false | Restarts the dynamic colour when the control points are rebuilt. |
| `_fxUseAlphaBlend` | false | Draws with alpha blending instead of additive blending. |
| `_fxUseTextureHueing` | false | Recolours the texture with the hue ramp. |
| `_fxUseHue` | false | Recolours the texture with the effect's hue. |

When the node starts, it copies some values with these rules:

- The tension it uses is `min(tension^4 + 0.01, 1)`.
- The maximum width is the stored value's absolute value. The minimum width is the absolute value, but at least 0.001.
- The tessellation distance is the absolute value, but at least 0.01.
- The tile distance and both radii are absolute values.

### 2.1 Where the bolt starts and ends

The bolt starts at the node's own position. It ends at the object that `_fxTargetName` names.

- `CASTER` is the caster.
- `TARGET` is the target.
- `NOTHING`, `NOTARGET` or an empty name gives no end.
- Any other name is a node of the same effect. When no node has that name, the caster is used.

The bolt ends at the end object's origin. When there is no end object, the end equals the start, and the bolt draws nothing.

## 3. Starting the node

When the node starts, it does the following, in this order:

1. It records the start time and the dynamic colour's start time as the current clock.
2. It fills four missing curves with defaults. The envelope shape gets `0`. The lightning shape gets `1`. The simulation influence gets `1`. The length colour gets `<1,1,1>`.
3. It sets the range of the envelope shape, the lightning shape, the simulation influence and the length colour to 0 through 1.
4. It does one ranged read, at the current clock with a start and a duration of 0, on each of these: the three envelope amounts, the spacing, the recreate time, the travel speed, the rotation speed, the rise speed, the scroll speed, the texture animation timer, the ramp start and the colour range. It does the same on the dynamic colour. The random width percent gets no ranged read.
5. It sets the recreate timer, the texture animation timer, the rotation speed, the random width factor and the scroll speed from their curves at time 0.
6. It resets the texture coordinates (section 4.4).

Step 4 decides how a time curve plays. A keyed curve with no cycle holds its last key for the whole life of the node. A keyed curve with a cycle plays once over the cycle and then holds its last key, whether its mode is Once or Loop. For example, Force Lightning's ramp start rises from -1 to 1 over 0.4 seconds and then stays at 1, so its bolt sweeps out once and then stays lit.

Every later read of a time curve during the node's life is a direct read at the time since the node started. The dynamic colour is the exception. It is read with a ranged read every time, so a looping dynamic colour does loop.

## 4. Updating the bolt each frame

### 4.1 The bolt frame

The node finds the bolt's start and end. When the bolt is shorter than 0.001, the node stops here and draws nothing.

The direction is the normalized line from the start to the end. The up vector is (0, 1, 0), unless the direction's height part is above 0.999, in which case it is (1, 0, 0). The side vector is the normalized cross product of the direction and the up vector. The final up vector is the cross product of the side vector and the direction.

### 4.2 Timers and per-frame values

1. When the recreate timer is above 0, it counts down by the frame time. When it reaches 0 or less, the node reads a new recreate time, a new rotation speed, a new random width factor and a new scroll speed. It resets the texture coordinates, removes every control point and, when the reset flag is set, restarts the dynamic colour. A recreate timer that starts at 0 never counts down, so those control points are never rebuilt.
2. The texture animation timer works the same way. When it runs out, the node reads a new timer and resets the texture coordinates.
3. When the node has no control points, it builds them (section 4.3).
4. When the per-frame flags are set, the node reads the rotation speed, the random width factor and the scroll speed again.
5. The colour range factor is `1 / max(|range|, 0.001)`. A missing range gives 1.
6. The ramp start is read. A missing ramp start gives 0.
7. The travel this frame is the travel speed times the frame time.
8. The three envelope amounts are read as absolute values. A missing amount gives 1.

The random width factor is `|(r * 2 - 1) * percent + 1|`, where `r` is a uniform random number from 0 to 1. A missing percent gives a factor of 1.

### 4.3 Building control points

1. The node reads the spacing as `max(|spacing|, 0.05)` and keeps it as the current spacing. A missing spacing gives 0.25.
2. Starting at a distance of 0, while the bolt length is greater than the distance, it adds a point at `distance / length` and adds a newly read spacing to the distance.
3. When fewer than 2 points were added, it adds a point at 0.5.
4. It always adds a point at 1.

A new control point gets two random numbers `a` and `b`, each from -1 to 1. Its offsets are `u = |a| / sqrt(a² + b²) * a` and `v = |b| / sqrt(a² + b²) * b`. Its position and its rise start at 0.

### 4.4 Texture coordinates

The texture offset is a random number from 0 to 1 when random initial UV is set, and 0 otherwise. When animate texture is set, the node picks one of four quarters of the texture's width at random. Otherwise the texture's full width is used.

### 4.5 Moving the control points

The points are kept in order from the start of the bolt to its end.

1. A new point is born when the second point's place along the bolt is greater than the current spacing. The client compares the spacing, which is a distance, directly with the point's place, which runs from 0 to 1. When a point is born:
   - the first point's place becomes the second point's place minus the spacing;
   - a new point with place 0 is added at the front;
   - the old second point's position is set to the new point's computed position;
   - the spacing is read again.
2. Every point except the front one moves along the bolt by the travel, up to a place of 1.
3. Every point's offsets turn around the bolt by the frame time times the rotation speed.
4. Each point's target position is `start + side * x + up * y + direction * z`, where:
   - `R` is the envelope radius at the point's place (section 4.6);
   - `x = R * u * width amount`;
   - `y = R * lerp(-depth amount, height amount, (v + 1) / 2)`;
   - `z = length * place`.
5. The point's rise grows by the rise speed times the frame time. The target position's height grows by the rise times the simulation influence at the point's place. The influence is never below 0, and a missing influence gives 0.
6. When the tension is 1 or more, or the point's position is still (0, 0, 0), the point moves to its target. Otherwise it moves from its old position toward the target by `1 + (tension - 1) * influence` of the way.
7. After all points move, when there are at least 3 points and the second-to-last point's place is 1 or more, the last point is removed.

### 4.6 Envelope radius and width

The envelope base is the maximum radius. When the envelope length is greater than the bolt length, the base is `max(minimum radius, length / envelope length * maximum radius)`. The radius at a place is `|envelope shape(place)| * base`.

The width base is the maximum width. When the envelope length is greater than the bolt length, the base is `max(minimum width, length / envelope length * maximum width)`. The width at a place is `|lightning shape(place)| * random width factor * base`. The node also keeps the width base divided by the maximum width, which section 5 uses for texture tiling.

## 5. Drawing the ribbon

1. The texture offset moves back by the frame time times the scroll speed.
2. For each pair of neighbouring control points, the number of spline steps is `max(2, floor(distance / tessellation distance + 0.25))`. A frame draws at most 250 steps in total.
3. The spline through each pair is a Catmull-Rom curve that uses the points before and after the pair. At the bolt's ends, the missing neighbour is the end point itself. When the first two of the four points are the same, the curve is a straight line.
4. The ribbon walks the spline. At each step it emits a ribbon slice at the previous spline position. The slice's place along the bolt is interpolated between the two control points' places. Its side direction is the normalized cross product of (the position minus the camera) and (the next spline position minus the position before). Its width and colour come from its place.
5. The last slice sits at the bolt's end, with a place of 1.

Each slice adds two vertices, one half a width to each side. Every slice after the first also adds a centre vertex halfway between the previous slice and this one. The texture's V coordinate grows by the distance between slices divided by (the width ratio times the tile distance), starting at the texture offset. The side vertices use the two edges of the texture's width range, and the centre vertex uses the middle. The centre vertex's V is the average of its two neighbours.

Each pair of slices draws 4 triangles. With `b` as the first slice's left vertex, the triangles are (b, b+2, b+1), (b, b+3, b+2), (b+2, b+4, b+1) and (b+2, b+3, b+4). Here b+1 is the right vertex, b+2 is the centre vertex, and b+3 and b+4 are the next slice's left and right vertices.

### 5.1 Colour

A slice's colour is the length colour at `(place - ramp start) * colour range factor`, multiplied by the dynamic colour at the time since the dynamic colour started. Each channel is packed into a byte as its value times 255, truncated. Only the low 8 bits are kept, so a channel above 1 wraps around.

## 6. Material

- The node draws with the same shader family as particles. It uses the hue variant when texture hueing or use hue is set.
- The bloom strength comes from the bloom mode, as it does for particles.
- When the node uses alpha blending, it blends by alpha. Otherwise it blends additively.
- With hueing, the hue ramp is packed into the shader's hue stops. The client reads the ramp's first four keys, or keys two to five when the ramp has more than four. The first stop's position must be above -1, or it becomes -0.999. Each later position must be above the one before it, or it becomes that one plus 0.001. A missing key repeats the last colour. A ramp that is not a keyed colour curve gives four grey stops at 0, 0.25, 0.5 and 0.75. The particle hue shader reads the first three stops.
- A node without a texture draws nothing.

## 7. Known gaps

Effect-level `_fxUseHue` (`hue_stops`) and master or group `multi_target_mode` (`Chained`, `Sequence`, and `Spread`) are now wired in `viewer_bodies::fx::lightning`.

These parts remain inferred or open:

- The mapping of the two blend settings to alpha blending and additive blending is inferred.
- What `_fxTileTexture` does was not traced. OpenHero repeats the texture when it is set and clamps it at its edges otherwise.
- A Perlin parameter's three lettered scales were not traced. OpenHero drives every axis by time. Six lightning nodes in the shipped data use one, all for the rise speed.
- A linked light is placed at the bolt's midpoint. The client's light placement and sizing were only partly read.
- The client shares one set of curve objects between all copies of a node. OpenHero gives each running node its own copy. This only changes which PingPong periods play backwards.
