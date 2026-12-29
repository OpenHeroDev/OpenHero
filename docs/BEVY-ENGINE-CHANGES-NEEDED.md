# Changes that need our copy of Bevy

This note lists the lighting improvements that OpenHero's own code cannot make
by itself. Each one needs a change to our patched copy of Bevy's renderer in
`third_party/bevy_pbr`. The separate shadow maps for lamps are written. None of
the other changes has been started.

A change there makes Cargo compile `bevy_pbr` again, along with every crate
that uses it. It is best to make all of these changes in one round, so that the
long build happens once.

## Six and eight shadow ranges for the sun

The sun's shadow is split into ranges, called cascades. The nearest range is
the sharpest. SWTOR offers 4, 6 or 8 ranges. OpenHero offers 1 to 4.

| Ranges | Where each range ends in SWTOR, in metres |
|---|---|
| 4 | 8, 32, 130, 500 |
| 6 | 5, 12.5, 34, 91, 245, 660 |
| 8 | 4, 10, 20, 40, 80, 160, 320, 660 |

- Bevy holds at most 4 ranges for a light. The limit is
  `MAX_CASCADES_PER_LIGHT` in `src/render/light.rs`. The size of the light's
  data in the shaders follows from the same number.
- OpenHero's own limits must rise with it. They are `MAX_SHADOW_CASCADES` and
  `SHADOW_DISTANCE_MAX` in the `input` crate, and the limit of 4 in
  `directional_shadow_cascades_for`.
- Bevy spaces the ranges evenly by ratio. The ends above must be set directly.
- Each range draws the scenery once more. Eight ranges at 2048 pixels take
  128 MB of graphics memory, and four take 64 MB. The frame time must be
  measured outdoors before and after.

The setting with 4 ranges needs no change to Bevy.

## Separate shadow maps for lamps

This change is written. It has not been compiled or tested yet.

SWTOR gives a shadow to every casting lamp near the camera, without a limit on
their number. It draws the lamps one after another into the same square map.
The map is twice as wide as the shadow resolution setting, so it is 2048 pixels
wide at a setting of 1024 and 4096 pixels wide at 2048.

Bevy keeps the lamps' maps in layers of the sun's shadow texture. Every map
there has the width of a sun range. Each map is a square that never turns with
its lamp. Our copy of Bevy now works as follows.

### The texture

- The spot lights have a shadow texture of their own. The sun's texture holds
  only the sun's ranges.
- The `SpotLightShadowMap` resource sets the width of one layer. The default is
  2048 pixels. The width is limited to the largest texture that the graphics
  card supports.
- A light either takes a whole layer or a quarter of one. A quarter has half
  the width and half the height of the layer.
- The lights get their places in a fixed order, so the same lights always get
  the same places. If the graphics card has too few layers, the last lights
  lose their shadow.
- A light's view is built again when its light, projection, texture, layer or
  quarter changes.
- The lights on one layer share one clear. The first light that draws into the
  layer clears all of it, even if that light has no objects to draw.
- If no lamp casts a shadow, the texture shrinks to a single pixel.

### The projection

- The `SpotLightShadowProjection` component stands beside a `SpotLight`. It
  supplies the position and direction of the map, its projection, a constant
  depth offset and the choice between a whole layer and a quarter.
- The projection can be a perspective or an orthographic one. It needs reverse
  depth and a finite far plane.
- Objects drawn for such a light get a slope scaled depth bias of -3.5. The
  value is negative because depth is reversed.
- The normal and depth biases of the `SpotLight` are not used for such a light.
- A point outside the map of such a light is lit.
- A light without the component keeps Bevy's square map and Bevy's biases, and
  takes a whole layer.

### The shaders

- The shader module `bevy_pbr::spot_shadow` finds the map of a light, projects a
  position into it and compares the depth. A lookup cannot read the quarter of
  another light.
- The texture is binding 39 of the view, and the data of each light is binding
  40.
- `spot_light_shadowmap_offset` leads from the index of a light to its data in
  binding 40. It used to lead to a layer of the sun's texture.
- Bevy's own spot light shadows and its volumetric fog use the new texture.

### Memory

- A lamp or point light that no camera sees now gives up its shadow views.
  They used to keep old shadow textures in memory.
- A layer takes 16 MB at 2048 pixels and 64 MB at 4096. Four lamps that each
  take a quarter share one layer.
- Bevy still makes the texture again whenever the number of layers changes.
  This can cost a moment when the player walks past a lamp. The texture could
  grow in steps and keep its size for a while.

## Reuse of lamp shadows

A lamp that casts shadows draws the objects around it again in every frame.
SWTOR does this too, so the reuse would only save time and would not bring
OpenHero closer to SWTOR. A shadow could be kept while nothing near its lamp
has changed.

- The lamps' own shadow texture comes from a shared pool, and every layer is
  cleared when it is drawn. The lamps would need a texture that stays from frame
  to frame.
- Each lamp would need a place that stays the same while the lamp is in use.
  Today the places move when another lamp gains or loses its shadow.
- Lamps that share a layer also share its clear. Each lamp would have to clear
  only its own quarter.
- Bevy would have to skip the drawing of a map whose lamp has not changed.
- A map must be drawn again when an object enters, leaves, moves or changes
  near its lamp. Moving characters, plants in the wind and scrolling cut-out
  textures must always be drawn again.
- A debug switch should turn the reuse off, so that the two pictures can be
  compared. A reused shadow must look identical to a fresh one. The reuse
  should be left out if that cannot be reached.

## Bloom of plain materials

The alpha of a solid pixel says how much that pixel blooms. OpenHero's own
shaders write that amount. Bevy's plain `StandardMaterial` writes an alpha of 1
for a solid surface, so such a surface blooms fully.

- The known cases are the grey stand-ins shown while an area loads, the wounds
  of cut limbs and the ring of the practice area.
- A see-through plain material raises the bloom amount of the surface behind it
  by its own opacity. Its blend should leave the alpha alone. The known cases
  are the lightsaber smears, the marks on bodies and walls that are blended,
  particles and effect models that use a plain material, the target ring and
  the mission markers.
- The change belongs in `src/render/pbr.wgsl`. A solid plain material would
  write 0, except where the picture's alpha means coverage.
- These cases can also be fixed one by one with an OpenHero material, without a
  change to Bevy.
