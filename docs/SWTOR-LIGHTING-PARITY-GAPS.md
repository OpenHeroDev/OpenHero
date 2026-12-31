# Remaining gaps in the SWTOR lighting

This note lists what still differs from SWTOR after the lighting work of
December 2026, what nobody has tested, and what is inferred instead of
confirmed. The formulas are in `SHADER-LIGHTING-MATH-SPEC.md` and
`SHADERS-COMPLETE-SPEC.md`. The changes that need our copy of Bevy are in
`BEVY-ENGINE-CHANGES-NEEDED.md`.

"SWTOR" is the retail game on its High settings, unless a line names another
preset. A lamp is a local light of a room. A lamp map is the shadow picture that
is drawn for one lamp.

## What the work covers

- Fog follows the direction to the sky, and it dims additive effects without
  adding colour to them.
- The edge light and the blending between shadow ranges follow SWTOR.
- Terrain has its painted colours, its own shine and SWTOR's hiding of repeated
  textures.
- Sunlight shines through leaves and grass.
- Highlights and glowing parts of solid surfaces bloom. A plain bright wall does
  not.
- The glow of a surface is added after the fog, in display values, at its
  authored strength.
- The bloom is added to display values, with SWTOR's weights of 0.2, 0.6 and 0.7.
- Lamps cast shadows, and each lamp has a shadow map fitted to its own shape.
- A lamp uses the real range that its room file stores.
- Light cones and layered effects have SWTOR's colour and brightness.
- Sun shadow distances and lamp shadows follow the graphics presets, apart from
  the differences listed below.
- Attack trails are hidden while lightsaber smears are on.
- A weapon is drawn at the start of an attack, and the first blade appears
  without a wait.

The user compared one place with SWTOR in the game, the entrance hall of the Jedi
Temple on Tython, and approved it. That was before the branch was merged with
`main`.

## Unfinished work

- The lamp snapshot command saves the values of the lamps. It does not save their
  shadow maps as pictures.
- The ignored tests that read the installed game have not been run for this work.
  They are in `viewer_fx`, `viewer_area` and `viewer_lighting`.
- No abilities have been traced through the whole engine to check their effects
  after the colour and brightness changes. The project's rule asks for 3 to 5.
- The unit tests of our copy of `bevy_pbr` have not been run. They cover the
  places of the lamp maps in the texture and the spare layers.
- `ready_blades`, which prepares blades before the first attack, has no test.
- The frame time that lamp shadows cost has not been measured.
- The plants that rely on the default wind strength of 100 have not been listed.
- Nobody has confirmed these in the game:
  - the light cones of the main menu
  - the pale sheets around the globe of the ship loading menu
  - the hidden attack trails
  - the delay before a lightsaber appears
  - interiors other than the temple hall
  - any picture of the version merged with `main`

## Known differences

### Terrain

- OpenHero mixes the layers of the ground and lights the result once. SWTOR
  lights the layers separately. OpenHero also scales the weights of the layers so
  that they add up to 1.
- The shine and the normal maps fade out between 85 m and 100 m.
- Lamps also light the copy of the ground that hides repeated textures.
- The reflections of 10 terrain materials differ.
- The edge between light and shadow on the ground is sharper than in SWTOR.
- Terrain never casts a shadow into a lamp map.

### Plants and grass

- The wind on grass differs, and so does the weight of each blade.
- The tangents of leaves, which turn their normal maps, differ.
- Lamps give no light through leaves. The rest of the lamp formula for plants
  does not match either.
- The number of shadow samples on plants follows our quality tiers.
- SWTOR works out cloud shadows and fog for each corner of a plant. OpenHero
  works them out for each pixel.

### Surfaces

- The edge light uses 0.65 of the room's value and stops at 2. SWTOR uses 1.15 of
  it.
- The sky reflection uses 0.45 of the room's value and stops at 2. SWTOR uses the
  whole value.
- Any outdoor room uses fog with two colours, whatever its own setting says.
- On a glowing surface, SWTOR removes the covered part of each lamp's light
  before the contrast curve. OpenHero removes it after the curve. The primary
  light follows SWTOR.
- 23 materials with several passes are solid in OpenHero. SWTOR blends them.
- Glass leaves out lamp light that has almost no green. SWTOR's glass does not.

### Bloom

- The blur is simpler than SWTOR's. The first step weighs its four samples by
  brightness to stop shimmer, and the kernel of the third tier is uneven.
- SWTOR writes the glow of glass, waterfalls and see-through effects into a bloom
  picture of its own. OpenHero has no such picture. A see-through surface leaves
  the bloom amount of what is behind it, as in SWTOR. Its own glow is therefore
  missing, except where its colour is above 1. This affects glass, waterfalls,
  holograms, stealthed bodies and see-through signs. An effect holds its bloom in
  its own colour.
- See-through surfaces drawn by the flat shader still write the bloom amount. A
  blended one adds the square of its opacity, and an additive one adds its whole
  alpha. SWTOR writes nothing there.
- The far mountains of the sky take neither the fog nor the light of the sky's
  own scheme when they are see-through.
- Highlights do not bloom where the fog hides the surface completely.
- `bloom_max` in the tuning files limits the bloom of a room. SWTOR has no such
  limit.
- Colour above 1 blooms by a share of our own. SWTOR's picture holds no colour
  above 1.
- SWTOR's picture stores 8 bits for each colour. OpenHero's picture can store
  more, so gradients and clamped colours differ slightly.
- The glow mask of characters is the average of the glow colour and is dimmed by
  fog. SWTOR uses the mask itself.
- Effects with the `AnimatedUV` shader still use the alpha of their flat colour
  and a bloom share of 10. The other layered effects no longer do.
- Many additive effects are about half as bright as before this work. They have
  not been compared with SWTOR one by one.
- Surfaces that Bevy's own shader draws write their opacity instead of a bloom
  amount. `BEVY-ENGINE-CHANGES-NEEDED.md` lists the known ones.

### Lamps and shadows

- The four most important lamps get a full-size map at the highest shadow
  settings, and the others get a smaller one. SWTOR gives every lamp a full-size
  map.
- A lamp map is at most 4096 pixels wide. SWTOR's rule would give 8192 at the
  largest setting.
- Creatures ignore a lamp once their surface turns away by more than 0.4. SWTOR
  uses 0.55. The heads of characters with a shared texture use 0.55, and SWTOR
  uses 0.4.
- The skin of furry bodies reads the ambient occlusion. SWTOR's does not.
- SWTOR limits the number of lights that effects may add. OpenHero does not apply
  that limit.
- Lamps more than 60 m away are not ranked for a shadow.
- SWTOR marks each object so that it can leave out its own shadow. OpenHero has no
  such mark.
- The extra blur of lamp shadows in cutscenes is missing.
- Lamps with a negative scale are not supported.
- Cut-out surfaces with a scrolling texture cast a solid shadow.
- The shadow rules for grass, hair and eyes are not confirmed.
- A small prop that is kept for a lamp map can also be drawn into the sun's
  shadow.
- A body that starts to cast shadows again does so with all of its pieces except
  the eyes, even if a piece was not meant to cast one.
- Scenery that was merged into one model of up to 80 m is drawn whole into a lamp
  map.
- The Low and Medium presets keep the sun's shadow. SWTOR turns it off.
- The Very High and Ultra presets differ from SWTOR in the number of shadow
  ranges and in their resolution.

### Light cones

- Cones are slightly too bright over black and too faint over walls of medium
  brightness.
- The bloom of a cone is sharp, because it is drawn in place.
- Cones made from a flipbook have no fog.
- 36 materials with the `AnimatedVFXAlphaBlend` shader are blended in OpenHero.
  They are probably solid in SWTOR.

## Inferences

These points were worked out from the data or chosen to fit it. None of them is
confirmed.

### Terrain

- The colour map is aligned by half a texel.
- The colour map stores red, green and blue in that order.
- The second direction of the ground's normal map points along positive Z.
- The ground textures are used without decoding them from sRGB.
- Terrain uses the variant of the surface shader that is made for height maps.
- Ground that the fog hides completely counts as fully lit when the smallest
  colour is added.

### Plants and grass

- The default plant numbers are (0.5, 100, 1, 0.3) and (1, 1, 1, 0).
- Missing colour bytes of a corner count as 0.
- The axes of the plant files match OpenHero's.
- Scattered `Grass` is lit as `Vegetation`.
- A plant that receives no shadow gets no sun on the side turned away from it.

### Surfaces and bloom

- A room without a sky colour uses a sky factor of 1.
- The glow mask of a surface is the glow colour divided by the surface colour.
- Holograms and stealthed bodies leave the bloom amount alone, as other blended
  surfaces do.
- Colour above 1 appears only on cameras whose picture can store it.

### Lamps and shadows

- A lamp without a shadow angle uses 60 degrees.
- A lamp with a shadow angle of 90 degrees gets no map.
- Only objects that a camera can see are drawn into a lamp map.
- A room that does not use the sun's shadow does not read lamp shadows either.
- Lamps are ranked by a formula of our own. A lamp that already has a map gets
  1.3 times its weight, and a lamp behind the camera gets a quarter.
- The shadow comparison blends between neighbouring pixels.
- The random turn of the shadow samples depends on the pixel's height and on the
  number of the frame.
- The constant depth offset also applies to directional lamps.
- A lamp whose shadow has faded out uses only the angle of its light.
- The blur keeps its width when a small map is part of a texture wider than 2048
  pixels.
- The first row of a lamp's picture is its top edge.
- The coarsest version of a model casts the shadow.
- Placeable objects cast shadows as ordinary scenery does.

### Light cones

- A cone's own pixels get back 1.2 times its bloom part.
- An additive effect adds the light that would fit over a wall with a display
  value of 0.1.
- Neither of SWTOR's two pictures holds a colour above 1.
- The shards around a lamp are its glass.

## Older code

This work replaced the older lighting functions of terrain and plants, the older
glow strength of world surfaces, and the bloom that was added in linear light. The
functions that lost their last caller in the merge with `main` were removed.

The following older code is still present, and nobody has audited it against
SWTOR in this work:

- `point_shadow_size` in `scene_setup.rs` and the `PointLightShadowMap` resource
  have no effect on lamps any more, because lamps use maps of their own.
- `swtor_uber_local_light` in `swtor_lighting.wgsl` has no caller. The function of the
  same name in `swtor_char_lighting.wgsl` is the one in use.
- `AnimatedUV` effects still use the older brightness formula.
- The `StandardMaterial` surfaces named in `BEVY-ENGINE-CHANGES-NEEDED.md` still
  use Bevy's own lighting and bloom amount.
- The table in section 6 of `SHADER-LIGHTING-MATH-SPEC.md` that compares SWTOR with
  OpenHero is older than this work. Only its rows on terrain names and bloom were
  updated.
- The lighting of water, ice, hair, eyes, skin and garments was changed only where
  it shares fog, lamps, shadows or bloom with other surfaces.
