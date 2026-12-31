# Water Specification

This document describes how a SWTOR water body is stored in a room file and how the game's water shader draws it. It is a clean-room functional specification. It describes observable data and shader math only.

## 1. Storage

A water body is an instance of `\engine\basewater.wtr` in a room file. The asset file itself is not in the archives. Everything a water body is lives in the instance's properties, beside the usual position, rotation and scale.

Each property is keyed by a 32-bit hash of its name. The table below lists every property the game names for water bodies. A number is stored as a 4-byte little-endian `f32` (room property type 4). A colour is stored as four floats (type 7). A map is stored as a path string (type 8).

| Hash | Name | Type | What it does |
|---|---|---|---|
| `0x6f62abaf` | `ShallowColor` | colour | The colour of shallow water. |
| `0xa4dee397` | `DeepColor` | colour | The colour of deep water. |
| `0xef241b39` | `GlossColor` | colour | The glint strength. The shader reads only its red channel. |
| `0x97bd57bc` | `NormalMap1` | path | The first normal map. |
| `0x97bd57bd` | `NormalMap2` | path | The second normal map. |
| `0xa0a2e891` | `NormalMap1CoordScale` | float | Repeats of the first normal map per game unit. |
| `0x073bb612` | `NormalMap2CoordScale` | float | Repeats of the second normal map per game unit. |
| `0xf39c5df1` | `NormalMap1Dir` | float | Scroll direction of the first map, in degrees. |
| `0x22232eb0` | `NormalMap2Dir` | float | Scroll direction of the second map, in degrees. |
| `0x309b8eda` | `NormalMap1Rotation` | float | Turn of the first map, in radians. |
| `0x03b54cdb` | `NormalMap2Rotation` | float | Turn of the second map, in radians. |
| `0x62720b6b` | `NormalMap1Speed` | float | Scroll speed of the first map. |
| `0x789e6caa` | `NormalMap2Speed` | float | Scroll speed of the second map. |
| `0xa1df4eb5` | `NormalMapScale` | float | Strength of the ripples. |
| `0x5430eb0f` | `SurfaceMap` | path | A volume texture of surface detail, such as foam. |
| `0xaf219c64` | `SurfaceMapCoordScale` | float | Tiling of the surface map, also used by the domain warp. |
| `0x9eb346d7` | `SurfaceMapShininess` | float | How much the surface map's alpha dims the glint. |
| `0xc7a1e914` | `DistanceOpacityScale` | float | How fast far water turns opaque. |
| `0xe19c6092` | `AngleOpacityScale` | float | How much a steep view makes water see-through. |
| `0x059903c4` | `ReflectionModulator` | float | Strength of the reflection and of the glint's colour. |
| `0x172a4ec2` | `SpecularPower` | float | Glint sharpness, as `SpecularPower * 63 + 1`. |
| `0x012a9c45`, `0x012a9c46`, `0x012a9c47` | `KneePosition1..3` | float | The depths where the opacity curve bends. |
| `0x79252003`, `0x79252004`, `0x79252005` | `KneeValue1..3` | float | The opacity curve's value at each bend. |
| `0x12265370` | `KneeValueAt1` | float | The opacity curve's value at full depth. |
| `0x34b33598`, `0x34b33599`, `0x34b3359a` | `SurfaceKneePosition1..3` | float | The bends of the surface map's depth curve. |
| `0x6eb96870`, `0x6eb96871`, `0x6eb96872` | `SurfaceKneeValue1..3` | float | The surface curve's value at each bend. |
| `0x27c3355c`, `0x27c3355d` | `SurfaceKneeValueAt0`, `SurfaceKneeValueAt1` | float | The surface curve's value at no depth and at full depth. |
| `0x9458550c` | `DepthModulator` | float | Scales depth when the game builds a depth map itself. |
| `0xc4f0c470` | `DepthFilterBlurriness` | float | Blur of a depth map the game builds itself. |
| `0x06c671d8` | `DepthTexture` | hex gzip text | The stored depth map (section 2). |
| `0x577aa423` | `wtrVertexData` | hex gzip text | The surface polygon (section 2). |
| `0x67d56c2c` | `wtrTextureIndex` | integer | Not used by the shader. Tython's bodies hold 1, 2, 4 or 5. |

A property a body does not store reads as 0. The three colours take the defaults of the game's water material instead: shallow `(0, 0, 1, 1)`, deep and gloss `(0, 1, 1, 1)`. The material's default normal map is a flat normal map, its default depth map is white, and its default surface map is `blacknoalpha`.

## 2. The two encoded properties

Both are hex text of one gzip member.

`wtrVertexData` holds `u8 version (1)`, `u16 n`, `n` points of three `f32` in game units relative to the instance, `u16 m`, and `m` `u16` triangle indices. Every point read so far has `y = 0`.

`DepthTexture` holds `u8 version (1)`, `u32 width`, `u32 depth`, and `width * depth` bytes. The bytes cover the surface polygon's bounds. Columns run along x from the smallest x, and rows run along z from the smallest z. The first and last samples sit on the edges of the bounds, so a sample's position is `min + index * extent / (count - 1)`. A byte of 255 is full depth.

## 3. Scrolling

Each frame the game adds a step to each normal map's offset:

```text
offset.xy += (cos(dir1 + rot1), sin(dir1 + rot1)) * Speed1 * dt * NormalMap1CoordScale
offset.zw += (cos(dir2 + rot2), sin(dir2 + rot2)) * Speed2 * dt * NormalMap2CoordScale
```

`dir` is `NormalMapNDir` in radians, and `rot` is `NormalMapNRotation`. An offset component that passes 1 is reduced by 1. The maps repeat, so the offset is equivalent to `fract(velocity * time)`.

## 4. The pixel shader

Positions and distances are in game units. One game unit is 10 metres. `P` is the world position, `V` is the unit vector from the surface toward the camera, and `dist` is the distance to the camera.

1. **Normal map lookups.** Each map's coordinates are `P.xz` scaled by its coord scale, turned by its rotation, and moved by its offset. A domain warp samples the first map at `P.xz * SurfaceMapCoordScale`, takes `.wy * 2 - 1`, and adds a fifth of it to both maps' coordinates. Both maps are then sampled, and their packed `.wy` channels (x in alpha, y in green) are added. The tangent normal is `normalize(((n1 + n2 - 1) * 2 * NormalMapScale), 1)`, with z up.
2. **World normal.** The across part of the tangent normal is scaled by `V.y² + 0.1`, so ripples fade when the water is seen from above: `N = normalize(tn.x * k, tn.z, tn.y * k)`.
3. **Fresnel.** `f = (1 - min(N·V, 0.4))⁴ + (1 - N.y) * 10`. When `N·V` is negative, the first term is 1.
4. **Depth curves.** `d` is the depth map's sample. The opacity curve `a(d)` is piecewise linear through `(0, 0)`, `(P1, V1)`, `(P2, V2)`, `(P3, V3)` and `(1, KneeValueAt1)`. The glint mask is 0 below `P1`, rises linearly to 1 at `P2`, and stays 1 above it.
5. **Opacity.** `angle = 1 - AngleOpacityScale * V.y`. `s = min(angle, a)`. The final Fresnel is `saturate(f * min(s * 1.75, 1) * ReflectionModulator)`. The far term is `clamp((DistanceOpacityScale * dist - 5) * 0.05, 0, 0.75)`. The base alpha is `max(fresnel, max(min(a * 3, 1) * angle * far, s))`.
6. **Glint.** The glint direction starts as the light's horizontal direction, turned away from the light. The tangent normal's part along it is removed, and the result is mapped back to world axes. The glint is `pow(saturate(dir · V), SpecularPower * 63 + 1) * 2 * GlossColor.r`. The final alpha is `glint * mask + base alpha`.
7. **Colour.** The body colour is `lerp(ShallowColor, DeepColor, a)`. The surface map is then blended over the body colour by its own alpha. It is a volume texture. It is sampled at `(P.xz + tn.xy * 0.01) * SurfaceMapCoordScale`, where `tn` is the tangent normal of item 1. Its third coordinate is the surface curve's value at `d`, limited to the range from 0 to 1. The surface curve is piecewise linear through `(0, SurfaceKneeValueAt0)`, the three surface knees and `(1, SurfaceKneeValueAt1)`. The volume repeats along all three axes. The glint, scaled by `ReflectionModulator`, is added. Where the surface map covers the water, its alpha times `SurfaceMapShininess` dims the added glint. The opacity in item 6 keeps the undimmed glint. The result is lit by the light ramp at `u = up * 0.5 + 0.5` on the lit row, where `up` is the light's height from item 8, times the diffuse light colour. The lit colour is then blended toward the environment map's reflection by the final Fresnel term. The environment map is sampled at mip level `min(dist * 0.75, 2.7)`.
8. **Clouds and fog.** The light's height is `up = L.up`. When the room has scrolling cloud shadows, it is `up = min(cloud * 0.4 + 0.6, L.up)`. This is a minimum and not a factor, so clouds change the water only where the light stands higher than 0.6. Fog and the minimum return colour are applied last, as in the other world shaders.

## 5. What OpenHero does

OpenHero reads every property in section 1 and draws each body with the math in section 4. The following parts differ from the game:

- **The depth map.** OpenHero always uses the stored `DepthTexture`. All 1,792 water bodies in the 68 areas that have water carry one. That the game's editor made these maps from the ground below is an inference.
- **The light frame.** The game's shader reads the light direction in a frame whose third axis is up. OpenHero treats that axis as the world's up axis. This reading makes the ramp lookup equal to the flat surface's `N·L` and makes the glint face the sun. It is an inference.
- **The surface map.** 1,765 of the 1,792 bodies name the blank `blacknoalpha` surface map, whose alpha of 0 gives it no effect. OpenHero does not load that map or sample it. The other 27 bodies name a real map, and OpenHero draws it. 11 of them are in `crl_main`, 9 in `man_main`, 5 in `zakuul_spire`, 1 in `hut_main` and 1 in `gameplay_persistence`. Some of these maps are flat files. OpenHero reads a flat file as a volume one layer deep, which is an inference.
- **Clouds.** OpenHero applies the scrolling cloud shadows of the body's own room. 71 of the 555 rooms with water turn them on, and those rooms hold 290 bodies.
- **Shoreline foam.** OpenHero can draw a thin line of foam along the edge of the water. SWTOR has no such foam. The Shoreline Foam option turns it on, and it is off by default. While it is off, the shader uses only the math in section 4 and the fade at the shore.
