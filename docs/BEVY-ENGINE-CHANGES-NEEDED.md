# Changes that need our copy of Bevy

This note lists the lighting improvements that OpenHero's own code cannot make
by itself. Each one needs a change to our patched copy of Bevy's renderer in
`third_party/bevy_pbr`. None of them has been started.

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

## Sharper and cheaper lamp shadow maps

SWTOR gives a shadow to every casting lamp near the camera, without a limit on
their number. It draws the lamps one after another into the same square map.
The map is twice as wide as the shadow resolution setting, so it is 2048 pixels
wide at a setting of 1024 and 4096 pixels wide at 2048.

- Bevy draws all of the lamps' maps first and keeps each one in a layer of the
  sun's shadow texture. Every layer has the size of a sun range, so a lamp's
  map has half the width it has in SWTOR.
- Bevy makes that texture again whenever the number of casting lamps changes.
  This can cost a moment when the player walks past a lamp. The texture should
  grow in steps and keep its size for a while.
- The memory grows with the number of lamps. A layer takes 16 MB at 2048 pixels
  and would take 64 MB at 4096.
- The lamps need a texture of their own with its own size. Maps of 4096 pixels
  for many lamps only fit in memory if several lamps share a layer, or if the
  lamps are drawn one after another as in SWTOR.

## Reuse of lamp shadows

A lamp that casts shadows draws the objects around it again in every frame.
SWTOR does this too, so the reuse would only save time and would not bring
OpenHero closer to SWTOR. A shadow could be kept while nothing near its lamp
has changed.

- Bevy keeps the lamps' shadows in layers of the sun's shadow texture. It takes
  that texture from a shared pool and clears every layer when it draws. The
  lamps would need a texture of their own that stays from frame to frame.
- Each lamp would need a layer that stays the same while the lamp is in use.
- Bevy would have to skip the drawing of a layer whose lamp has not changed.
- A layer must be drawn again when an object enters, leaves, moves or changes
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
