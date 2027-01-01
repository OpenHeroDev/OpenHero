# Complete Shader Effect Specification

This document describes every effect in the retail shader bundle. It covers the effect model, the permutation system, the shared passes, and the exact math of each effect family. It is a clean-room specification. It contains no addresses, offsets, class names, or disassembly.

The bundle is `shaders/shaders.bin`. It holds 642 compiled effect entries under 167 effect names. The entries contain 1543 distinct pixel shaders and 212 distinct vertex shaders. The machine-readable contract is `shader-effect-contract.json`.

## 1. Bundle and effect model

The file starts with a version word (5) and an entry count (642). A table of 642 fixed-size records follows. Each record stores the effect name, the permutation name, a flag word, and the byte size of the effect blob. The blobs follow the table in record order with no gaps.

Each blob is a compiled Direct3D 9 effect. A blob holds parameter descriptors, technique definitions, pass definitions, render-state assignments, and the compiled vertex and pixel shaders. Every shader carries a constant table that names its uniforms and sampler bindings.

A technique is a named draw variant, for example `nobones_opaque` or `heightmap`. A technique holds one or more passes. A pass names a pixel shader and usually a vertex shader. Most passes set no render state of their own, because the renderer phase chooses depth, culling, and blending. A small number of passes override culling, depth, or blending, and those overrides are listed with the effect.

The effect name selects the material model. The permutation name selects compile-time features inside that model. The material system then picks a technique from the effect by the object type and the active render conditions.

## 2. Permutations

The permutation name is the effect name followed by zero or more feature tags.

| Tag | Flag bit | Meaning |
| --- | --- | --- |
| `#firstPass` | 1 | The base lighting pass. It writes the lit colour and the bloom mask. |
| `#emissive` | 2 | Adds the emissive term after fog. |
| `#envmap` | 4 | Adds the environment cubemap reflection. |
| `#usesFur` | 16 | Compiles the fur shell path for `SkinB` and the atlas character effects. |

The bundle stores every combination that ships. A base entry without tags is the additive local-light pass for lit effects, or the only pass for unlit effects. For example, `Uber` is the additive per-light pass, `Uber#firstPass` is the directional base pass, and `Uber#firstPass#emissive#envmap` is the base pass with both optional terms.

Two name prefixes mark non-retail variants of the same effect. `minspec_` compiles the same math with reduced shader cost, mainly fewer shadow taps and simplified branches. `debug_` compiles debug visualisations such as normal, gloss, or lighting-component views. The shipped game selects the normal, `minspec_`, or `debug_` set from the graphics options and the debug flags. The math below describes the normal set and notes the reduced paths where they differ.

## 3. Technique names

The bundle uses 111 technique names. The most common are listed here with their role.

| Technique | Role |
| --- | --- |
| `nobones_opaque` | Static opaque geometry. |
| `bones_opaque` | Skinned opaque geometry. |
| `nobones_opaque_noselfshadow` | Static geometry that receives shadows but does not cast on itself. |
| `bones_opaque_noselfshadow` | Skinned geometry with self-shadowing disabled. |
| `nobones_opaque_fade`, `bones_fade`, `nobones_fade` | Player dissolve and distance fade. |
| `nobones_opaque_ssao`, `bones_opaque_ssao`, `nobones_opaque_noselfshadow_ssao` | Opaque geometry with the screen-space occlusion texture. |
| `nobones_opaque_bloom`, `bones_opaque_bloom` | Opaque geometry that writes the bloom mask to the second colour output. |
| `nobones_opaque_noselfshadow_instanced` | Instanced static geometry. |
| `heightmap`, `heightmap_ssao` | Terrain. The second one does not read the occlusion texture (section 12.4). |
| `AtlasBody`, `AtlasHead`, `AtlasBody_fade`, `AtlasHead_fade` | Atlas character skinning. |
| `frond`, `leaf`, `leafMesh`, `branch` | Vegetation and tree parts. |
| `grass` | Grass blades. |
| `nobones_opaque_water` | Water surface. |
| `nobones_transparent`, `bones_transparent` | Transparent geometry. |
| `additiveBlending`, `additiveBlendingBloom`, `opaqueBlending`, `opaqueBlendingBloom` | Unlit particle and effect blending. |
| `alphaBlending`, `alphaBlendingBloom` | Alpha-blended particles and effects. |

A pass is usually named `BaseColor` or `Depth`. `Depth` passes are depth-only or depth-and-alpha-test passes. Some effects also use `AlphaTest`, `Shadow`, `Blur`, `Composite`, or named passes such as `horizontal_blur` and `vertical_blur`.

## 4. Render states

Most passes inherit their state from the active renderer phase. The phases cover opaque, alpha-tested, alpha-blended, additive, additive-alpha, colour-multiply, lit-transparency, depth prepass, directional shadow, point-shadow, wireframe, collision, and construction-grid draws.

Only a small set of passes override state in the effect blob. The observed overrides are these.

- Depth off, depth write off, alpha blend off, cull none, fog off. Used by full-screen post passes and some debug passes.
- Depth off, cull clockwise, fog off. Used by screen-space overlays and some particle paths.
- Depth on, depth write on, fog off. Used by depth prepasses and shadow passes.
- Alpha blend off with `SrcBlend = ONE` and `DestBlend = ONE`. Used by additive passes that do not rely on the phase.
- Cull back or cull front alone. Used by two-sided foliage and decal paths.

Alpha test uses `AlphaRef` and the comparison set by the phase. The common test discards a pixel when `tex.a * vertexAlpha - AlphaRef` falls below zero. Alpha reference values come from the material definition, not from the effect.

### 4.1 Which pass draws a blended effect

The material alpha mode selects the pass, and the technique suffix selects the shader pair inside the effect.

- Opaque disables blending and enables depth write.
- Masked keeps blending off and enables the alpha test.
- AlphaBlend sets `SrcBlend = SRCALPHA`, `DestBlend = INVSRCALPHA`, and disables depth write.
- Additive sets `SrcBlend = ONE` and `DestBlend = ONE`.
- Additive alpha sets `SrcBlend = SRCALPHA` and `DestBlend = ONE`.

Three examples show the pattern. `BlasterBolt` ships only `additiveBlendingBloom` and `additiveBlendingNoBloom`, so it is drawn by the additive pass. `Particle` ships opaque, alpha, additive and additive-alpha techniques, so its material alpha mode picks one of the four passes. `AnimatedFlipbookAlphaBlend` ships opaque and transparent techniques for static and skinned geometry, so the transparent ones go to the alpha-blend pass and the opaque ones to the opaque pass. These assignments are inferred from the technique names and the pass states. They were not confirmed with a live frame capture.

## 5. Shared lighting and output stages

Every lit effect shares the same lighting skeleton. The effect-specific sections below only list the terms that replace or extend this skeleton.

### 5.1 Normal unpack

The rotation map stores the tangent-space normal and the opacity in one RGBA texture.

```
nx = tex.a * 2 - 1
ny = tex.g * 2 - 1
nz = sqrt(max(0, 1 - nx*nx - ny*ny))
opacity = 1 - tex.r
N = normalize(nz * N_vertex + nx * T + ny * B)
B = cross(N_vertex, T) * tangent.w
```

Some effects use a second rotation map and blend the two normals. `Rock` and `Waterfall` use two maps.

### 5.2 Ramp lighting

The ramp texture is sampled with the surface light term and the shadow term.

```
u = NdotL * 0.484375 + 0.5
v = shadow * 0.5 + 0.25
ramp = tex2D(rampLightMap, float2(u, v)).rgb * 1.05
boost = shadow * 0.15 * saturate(NdotL) + 0.925
base_light = ramp * boost * diffuseLightColor.rgb
```

The local-light pass uses a different boost.

```
boost = 0.5 + shadow * 0.15 * saturate(NdotL) + saturate(saturate(-0.25 - NdotL) + shadow) * 0.45
```

### 5.3 Shadow term

The shadow term is the product of the soft terminator, the shadow map comparison, and the cloud shadow.

```
term = saturate((NdotL + 0.1) * 6.0)
shadow = pcf * term * cloud
```

When shadows are disabled, `shadow = term * cloud`. The character and world first passes use the same comparison. The PCF kernel is a rotated 3x3 plus a 3x3 wide tap pattern, with per-pixel dithering from the pixel position, the shadow-map ID, and two dither offsets.

### 5.4 Specular

```
H = normalize(L + V)
spec_power = gloss.a * 63.0 + 1.0
spec = pow(saturate(dot(N, H)), spec_power) * gloss.rgb * saturate(shadow * 2.0 + 0.3333)
```

### 5.5 Rim and sky reflection

```
rim_gloss = saturate(dot(gloss.rgb, 0.5)) * 0.6 + 0.15
rim_up = saturate(1.1 - N.y * N.y)
rim_fresnel = saturate((0.5 - abs(dot(N, V))) * 2.5)
rim = rim_fresnel * rim_gloss * rim_up
sky_y = normalize(reflect(-V, N)).y * 0.5 + 0.5
sky = pow(abs(sky_y), gloss.a * 16.0 + 3.0)
```

The rim blends toward `advEnviroLightingParams.y` and the sky term scales by `advEnviroLightingParams.z`.

### 5.6 Fog

```
dist = length(clip_pos.xyz)
fog_amount = saturate(dist * FogParams1.x) * FogParams0.x
           + saturate(dist * FogParams1.y - FogParams1.z) * FogParams0.y
fog_colour = IsTwoColorFog ? FogColor0.rgb + FogColorRange.rgb * saturate(dist * FogParams0.z - FogParams0.w)
                          : FogColor0.rgb
```

When two-colour fog is on, the elevation blend uses `sky_t = saturate(((world.y - camera.y) * 1.75) / view_dist)`, blends toward `FogColorSky`, and scales the fog amount by `1 + sky_t * (FogColorSky.w - 1)`, so a value of 1 changes nothing.

While the game draws an additive surface or effect, it sets every fog colour to black and leaves the fog amount alone. The fog then dims the added light by `1 - fog_amount`. It never adds light of its own, so the black parts of a mask stay invisible.

### 5.7 Bloom mask

The forward target stores the bloom mask in alpha.

```
spec_lum = dot(eff_light * gloss.rgb, 0.333)
spec_bloom = max(0, spec_lum * (shadow * spec_power_term - bloomParams1.z) * bloomParams1.w)
alpha = alphaAsBloomAmount.y * min(opacity, DiffuseTextureAlphaMax)
      + (spec_bloom + bloomParams.x * emissive_bloom) * alphaAsBloomAmount.x
```

Effects with a second colour output write the bloom colour there instead. In that case the main alpha is the material opacity and the second output carries the bloom weight.

## 6. Lit world effects

### 6.1 Uber

`Uber` is the world material. The base pass is documented in `SHADER-LIGHTING-MATH-SPEC.md` sections 2 and 3. The facts that matter for the other variants are these.

- The base pass uses the ramp term, Phong specular, rim, hemisphere sky reflection, the contrast curve `pow(abs(lit), 1.08 - 0.13 * NdotL * shadow)`, fog, and the alpha bloom mask.
- The additive per-light pass uses the light illumination map and falloff map, discards fragments when `dot(atten, 1) < 1/128`, and uses the local-light boost.
- The environment map term uses the reflection vector, a gloss-driven mip level, and a Fresnel weight derived from the diffuse alpha and `N.y`.

### 6.2 UberHueable

`UberHueable` adds the designer hue path to `Uber`.

Textures: the standard world textures plus `designerHueMap` and `playerHueMap`.

Uniforms: `hue1`, `hue1accent`, `hue1specular`, `hue2`, `hue2accent`, `hue2specular`, `hue3`, `hue3specular`, and `uvscale`.

Math: the hue map selects one of three designer palettes. The shader computes the hue weights from the map and then:

```
albedo = diffuse * (hue1 * w1 + hue2 * w2 + hue3 * w3)
specular_tint = hue1specular * w1 + hue2specular * w2 + hue3specular * w3
```

The accent colour replaces the diffuse tint in the accent regions. The rest of the lighting is the `Uber` skeleton. The permutation also changes the screen-space occlusion curve to `ao = s * (0.5 * s + 0.5)`, while the character first passes use `ao = s * s`.

### 6.3 UberScrolling

`UberScrolling` adds a scrolling animated texture to the world material.

Textures: the standard world textures plus `animatedTexture2`.

Uniforms: `scrollingControlParams`, `scrollingVisualParams`, `scrollingOffsetParams`, and `animatedTexture2`.

Math: the vertex preshader computes the animation from the elapsed clock.

```
t = Clock
scroll_i = t * animTexUVScrollSpeed_i.xy
angle_i  = frac(t * animTexRotationSpeed_i.x / (2*pi) + 0.5) * 2*pi - pi
```

It stores the sine and cosine of each angle and the scroll offset for the three texture sets. The vertex shader subtracts `animTexRotationPivot`, rotates, adds the pivot back, and adds the scroll, which is the same transform `AnimatedUV` uses.

`UberScrolling` never reads `ClockRandomOffset` or `usesUniformClock`. Every instance animates on the scene clock, so two copies of the same material stay in phase.

The animated texture is sampled with the rotated and scrolled coordinate and combined with the diffuse before lighting.

The `#firstPass` techniques also sample a scrolling light mask. The pixel preshader turns the triple into three constants:

```
inv_visual_x  = 1 / scrollingVisualParams.x
inv_visual_y  = 1 / scrollingVisualParams.y
control_limit = scrollingControlParams.x - 1
```

The pixel shader adds `scrollingOffsetParams` to the light-space position, scales the pair by those reciprocals, and wraps it over a 16-unit period. It samples the falloff and illumination maps there, squares and normalises the illumination, and multiplies the two. `scrollingVisualParams.z` and `.w` are the contrast and bias of the result. The mask scales the ramp light by `0.925 + 0.15 * N.L * shadow * mask`, so the scrolling lookup varies the key light by up to 15 percent.

`scrollingControlParams.x` is an on-off switch that keeps the mask at 1 when it is below 1. The other components are not read. The permutations without `#firstPass` declare the triple but never read it.

The triple is not specific to `UberScrolling`. Twenty-two effect families build the same three constants with the same formulas in their pixel preshader, among them `Uber`, `Rock`, `Ice`, `Garment`, `GarmentScrolling`, `Creature`, `AtlasBody`, `AtlasHead`, `Water`, `Vegetation` and `TerrainAntiTile`. The constants sit in different slots in different programs, but the formulas do not change. The falloff and illumination maps are sampled across that family too, so the scrolling light mask belongs to the lit world and character materials in general. `UberScrolling` is the variant this document works through in detail.

### 6.4 UberEnvBlend

`UberEnvBlend` blends a second environment material over the base material.

Textures: `envBlendDiffuse`, `envBlendNormal`, and optionally a crevice map.

Uniforms: `envBlendParams1`, `envBlendParams2`, `envBlendEnableCreviceMap`, and `envBlendMaterialTileMult`.

Math:

```
uv2 = world_xz * envBlendParams2.y * envBlendMaterialTileMult
blend_diffuse = tex2D(envBlendDiffuse, uv2)
blend_normal  = tex2D(envBlendNormal, uv2)
blend = saturate(envBlendParams1.z * mask + texcoord0.y + envBlendParams1.w)
```

The blend value mixes the base albedo and normal with the environment albedo and normal. The result then runs the `Uber` lighting skeleton. When `envBlendEnableCreviceMap` is set, the crevice map darkens the blend in creases.

### 6.5 Rock

`Rock` extends the world material with a triplanar rock projection.

Textures: `diffuseMap`, `diffuseMap2` (the rock texture), `glossMap`, and the standard shadow and ramp maps.

Uniforms: `RockProjectionColor`, `RockProjectionScale`, and `uvscale`.

Math: the shader samples the rock texture three times along the object axes, using the squared world normal as the blend weight.

```
w = N * N
w = w / dot(w, 1)
uv = texcoord3 * 10.0 * uvscale
sx = tex2D(diffuseMap2, uv.zy)
sy = tex2D(diffuseMap2, uv.xz)
sz = tex2D(diffuseMap2, uv.xy)
rock = lerp(lerp(sx, sy, w.z), sz, w.y)
```

The projection is tinted and mixed into the base albedo.

```
proj = lerp(RockProjectionColor.rgb, rock.rgb, 0.4)
luma = dot(diffuse.rgb, float3(0.299, 0.587, 0.114))
tinted = proj * lerp(diffuse.rgb, luma, 0.5)
diffuse.rgb = diffuse.rgb + RockProjectionColor.w * (tinted * 2.0 - diffuse.rgb)
```

The projection is inside a branch that the shipped effect enables for this material. The branch is compiled on in every `Rock` permutation. The rest of the shader is the `Uber` base pass, including the contrast curve, rim, and fog.

### 6.6 TerrainAntiTile

`TerrainAntiTile` uses the `Uber` lighting skeleton with the terrain splat. The base pass is documented in `SHADER-LIGHTING-MATH-SPEC.md` section 2. Few terrain materials use it: 76 of the 79 terrain materials that were checked derive from `Uber`, and the other three belong to Tython. The anti-tile stage blends in a second, turned copy of the texture with distance, so that the repeated tile pattern breaks up. The weight of the copy is `saturate((d - 1.5) * 0.25)`, where `d` is the distance in units of ten metres.

### 6.7 Vegetation, VegetationHighQuality, Grass, Tree

These four effects share one lighting model. The first passes behave as follows.

`Vegetation` uses leaf cards and billboards. The vertex shader bends the card with the wind matrices and computes two light terms.

```
ramp_u = ((dot(N, L) * 0.484375 - 0.5) * scale + 0.5) * lerp(1, vertex_colour.x, vegetationParams1.x) + 0.5
translucency = pow(saturate(dot(-toCamera, L)), 10) * vertex_colour.x * vegetationParams2.z
```

The pixel shader uses `s = cloud * shadow`, samples the ramp at `(u, s * 0.5 + 0.25)`, and computes:

```
bw = saturate(s + 0.4) * translucency
light = (diffuse * (ramp + 0.2) * bw + ramp) * diffuseLightColor
out = diffuse * light
gamma = 1.08 - 0.13 * (s * ndotl + luma(diffuse * (ramp + 0.2) * bw))
```

`Grass` uses the blade colour in the vertex colour.

```
u = ndotl * 0.5 + 0.5
back = vertex_colour.rgb * vertex_colour.a * s * ramp * vegetationParams2.z
out = (diffuseLightColor * ramp + back) * diffuse * vertex_colour.rgb
```

Grass uses the same contrast curve with `luma(back)`.

`Tree` uses the same model for `branch`, `leaf`, `leafMesh`, and `frond` techniques. The leaf techniques add the alpha test and the leaf-angle wind rotation. The branch technique uses the bark texture and no translucency.

`VegetationHighQuality` adds a normal map and a highlight from the gloss map to the lighting of `Vegetation`. The highlight also sets how much the leaf blooms. Its technique list also includes the emissive and envmap permutations.

`vegetationParams1` and `vegetationParams2` are material inputs. They default to `(0.5, 100, 1, 0.3)` and `(1, 1, 1, 0)`.

### 6.8 Water

`Water` is documented in `SHADER-LIGHTING-MATH-SPEC.md` section 5. The base pass adds these facts.

- The vertex shader writes the world position, the clip position, the base UV, and the object-space key-light direction.
- The base normal is a domain-warped sample of the water normal map. Two counter-scrolling samples are summed.
- The Fresnel term is `(1 - min(max(dot(N, V), 0), 0.4))^4 + (1 - N.y) * 10`.
- The shallow and deep colours blend by depth, and the gloss colour drives the sun specular.

The `#envmap` permutation replaces the single reflection sample with the environment cubemap and the gloss-driven mip.

### 6.9 Waterfall

`Waterfall` is a two-layer scrolling water sheet with foam.

Textures: `diffuseMap`, `rotationMap1`, `animatedTexture2` (the foam mask), and `rampLightMap`.

Uniforms: `waterfallParams1` through `waterfallParams5`, `diffuseFlatColorProp`, `DiffuseTextureAlphaMax`, fog, and bloom.

Math:

```
n1 = tex2D(rotationMap1, uv * waterfallParams4.z + offset1).wy * 2 - 1
n2 = tex2D(rotationMap1, uv * waterfallParams5.z + offset2).wy * 2 - 1
N  = normalize((n1 + n2 - 1) * waterfallParams5.w)
```

The shader builds a tangent frame from the surface normal and the vertical axis, then adds a second normal sample for the foam layer. The Fresnel term is `pow(saturate(dot(reflect(-V, N), N2)), 64)`.

The two water textures scroll at different rates.

```
uvA = uv * waterfallParams1.z + offsetA
uvB = uv * waterfallParams2.z + offsetB
mask = tex2D(animatedTexture2, foamUV).w
water = lerp(tex2D(diffuseMap, uvA), tex2D(diffuseMap, uvB), mask)
```

The colour is `water * (diffuseFlatColorProp + waterfallTint * water)`. The alpha is `saturate(waterfallParams1.w * foam + saturate(1 - waterfallParams4.w * luma(water)))`, clamped to `DiffuseTextureAlphaMax`. The lit result adds `2 * ramp_light * Fresnel` to the textured colour, then applies fog and the alpha bloom mask.

`WaterfallEnvOverride` uses the same math with `environmentMapOverride` in place of the standard environment map. It is used when a room supplies a local reflection probe.

### 6.10 MapWater

`MapWater` is the flat map-mode water. It draws a constant colour `(0, 0, 0.5, 1)` with no texture and no lighting. The map renderer draws it under the map geometry.

### 6.11 SimpleParallax

`SimpleParallax` is the generic parallax material.

Textures: `diffuseMap` (colour) and `diffuseMap2` (height).

Uniforms: `parallaxHeightMultiplier`, `diffuseFlatColorProp`, `AlphaRef`, and `alphaAsBloomAmount`.

Math:

```
h = tex2D(diffuseMap2, uv).r * parallaxHeightMultiplier
V = the unit vector toward the camera in tangent space
offset = -V.xy * h * sign(V.z) / 512
colour = tex2D(diffuseMap, uv + offset) * diffuseFlatColorProp
```

The alpha test is `clip(colour.a - AlphaRef)`. The bloom alpha is `colour.a * alphaAsBloomAmount.y`.

### 6.12 Skydome

`Skydome` outputs the unlit sky texture.

```
oC0.rgb = tex.rgb
oC0.a = saturate(dot(tex.rgb, 0.33333) - bloomSkyboxParams.x) * bloomSkyboxParams.y
```

## 7. Character effects

The base character shaders are documented in `SHADER-LIGHTING-MATH-SPEC.md` section 4. This section records the variants that the earlier specification did not cover.

The character vertex shaders come in two forms. The full form computes the key light per vertex as `pointLight01_Dir - pointLight01_Dir.w * worldPos + lightDirModifier`. The preset form folds the first and last terms on the CPU into one constant, `pointLight01_Dir + lightDirModifier`, and the shader writes that constant straight to the light interpolator. The two forms agree when the light is directional.

The slot that holds the folded value depends on the vertex program, and the slot number is not part of the material contract. A skinned program keeps its bone matrices in a block of slots, so its layout moves up and the fold lands in a different slot than in the unskinned form of the same effect. Both forms compute the same value, and the shader writes it straight to the light interpolator, so a reimplementation needs only the folded constant and the light that produces it.

### 7.1 SkinB with fur

`SkinB#usesFur` and `SkinB#firstPass#usesFur` add the fur shell path. The shell samples the same skin maps, offsets the normal by the fur direction map, and alpha-tests the fur strand mask. The lighting, subsurface ramp, specular, and flesh sheen are the same as `SkinB`.

### 7.2 GarmentScrolling

`GarmentScrolling` adds a scrolling cloth texture to `Garment`.

Textures: the garment set plus `animatedTexture1`.

Math: the animated texture is sampled at the scrolling UV and mixed into the albedo before the palette and specular stages. The technique also has a bloom variant that adds the bloom mask to the second output.

### 7.3 HighQualityCharacter

`HighQualityCharacter` is the cutscene character material. It adds three lighting features over `Garment`.

- It samples the ramp three times for the key, ambient, and wrap terms.
- It samples `animatedWrinkleMap` and `animatedWrinkleMask` and perturbs the normal by the masked wrinkle vector.
- It applies the SSAO curve `ao = s * s` in the SSAO technique.

The albedo and palette stages are the same as `Garment`. The specular exponent is `gloss.a * 64 + 1`.

### 7.4 Creature

`Creature` is the non-humanoid character material. It combines the `SkinB` and `Garment` stages.

- It samples the palette mask, the palette map, the diffuse, the gloss, and the direction map.
- It uses the `SkinB` subsurface ramp only when the palette mask selects skin.
- It uses the anisotropic hair highlight when the palette mask selects hair.
- The specular exponent is `gloss.a * 64 + 1`, and the palette metallic term is added for armour regions.

### 7.5 AtlasBody and AtlasHead

`AtlasBody` and `AtlasHead` are the texture-atlas character materials. The atlas stores several material regions in one texture, and the shader selects the region from the vertex UV. The first pass is documented in `SHADER-LIGHTING-MATH-SPEC.md`. The `#firstPass#usesFur` permutations add the fur shell. The `ShadowMap_AtlasBody` and `ZPrepass_AtlasBody` effects pair with them.

### 7.6 ForceGhost

`ForceGhost` is the transparent ghost overlay.

Textures: `diffuseMap` and `glossMap`.

Uniforms: `hologramConstants`, `ParticleHue0`, and `bloomMaterialParams`.

Math:

```
base = tex2D(diffuseMap, uv).rgb * hologramConstants.x
glow = tex2D(glossMap, uv)
glow.rgb = (glow.a >= 0) ? glow.rgb : ParticleHue0.rgb
alpha = min(hologramConstants.y, glow.a)
colour = base + hologramConstants.x * glow.rgb
oC0 = colour
oC1.rgb = colour * bloomMaterialParams.y
```

The ghost has no lighting and no fog. The alpha is capped by `hologramConstants.y`.

### 7.7 Holo

`Holo` is the hologram projection material. It is a pass over the screen and not a surface shader.

The actor is first drawn with its own lit materials into a picture of its own, which starts out empty. That drawing tests and writes depth and does not blend, so only the surface nearest to the camera is left. `Holo` then draws that picture over the scene as a rectangle around the actor, at the depth of the actor's centre. The rectangle is depth tested against the scene and blended with `ONE, INVSRCALPHA`.

Textures: `diffuseMap`, the picture of the actor, sampled at the pixel and at four pixels to each side of it.

Uniforms: `Clock`, `projectorHue0` through `projectorHue3`, the scanline colour in `projectorColor`, and `bloomMaterialParams`.

Math, on encoded colours, where `y` is the pixel's row and `H` is the height of the screen:

```
jump = sin(2.5 * (Clock - 0.02 * y / H))
u = (jump >= 0.999997) ? u + jump * 0.02 - 0.01 : u
band = (sin(Clock - 6 * y / H) >= 0.99937) ? 0.2 * scanline : 0
tex = tex2D(diffuseMap, uv)
discard if dot(tex.rgb, 0.3333) < 0.0001
edge = (exactly one side sample has alpha 0) ? 3 : 1
m = max(tex.r, tex.g, tex.b)
ramp = lerp(hue3, hue2, saturate(3 * m))
ramp = lerp(ramp, hue1, saturate(3 * (m - 0.3333)))
ramp = lerp(ramp, hue0, saturate(3 * (m - 0.6666)))
lines = 2 * pow(abs(sin(y * 0.5)), scan_power)
colour = 0.5 * (tex.rgb + lines * (ramp * edge + band))
oC0.rgb = colour
oC0.a = tex.a * 0.6
oC1.rgb = colour * bloomMaterialParams.y
```

The variant without a bloom target multiplies `colour` by `1 + bloomMaterialParams.y` instead. OpenHero takes `scan_power` as 1 and the actor's alpha as 1. Both are inferred. The pass has no lighting, rim light, noise or fog of its own. The light and shade on a hologram come from the actor's own materials.

## 8. Unlit particle and effect materials

### 8.1 Particle

`Particle` is the unlit particle base.

Textures: `diffuseMap` and `zPrePassDepthTexture`.

Uniforms: `FogParams0`, `FogParams1`, `SoftParticleParams`, `bloomMaterialParams`, `ParticleParams0`, and `DiffuseTextureAlphaMax`.

Math:

```
tex = tex2D(diffuseMap, uv)
clip(tex.a * vertex_alpha - 1/128)
scene_depth = tex2D(zPrePassDepth, screen_uv).r
fade = pow(saturate((scene_depth - particle_depth) / soft_range), soft_sharpness)
fade = lerp(fade, 1, saturate((view_z - 15) * 0.25))
colour = tex.rgb * vertex_colour
fog_atten = 1 - saturate(fog_amount * 0.75)
out = colour * fog_atten
```

The discard depends on the blending of the particle:

- **Alpha blending:** the shader discards a pixel whose `tex.a * vertex_alpha * fade` is below `1/128`.
- **Additive with source alpha:** the shader discards a pixel whose `tex.a * vertex_alpha` is below `1/128`, and a pixel whose colour has a luminance below `1/128`. The luminance is `dot(colour, (0.299, 0.587, 0.114))`, without the alpha and before the fade.
- **Additive without source alpha:** the shader discards a pixel whose `colour * fade` has a luminance below `1/128`. It does not test the alpha.

The colours in these tests are stored (gamma encoded) values. A renderer that works in linear light must encode the colour before it tests the luminance. Otherwise the threshold is about a tenth of full brightness on the screen, and faint glows lose their soft edges.

The soft-particle fade removes the hard intersection between the particle and scene geometry. The fade is disabled beyond 150 to 190 metres.

The vertex stage runs one preset. It turns `SoftParticleParams.x` into a boolean that selects whether the particle depth is written from the ordinary projection or from the unmanipulated projection.

The pixel preshader computes `1 / SoftParticleParams.y`, the reciprocal of the soft range, and the shader multiplies it into the depth difference. The hue variants also precompute the three hue band widths as reciprocals and the colour difference of the first and last band.

`ParticleAnimating` adds a flipbook frame index and blends the current and next frame. `ParticleHue` adds the three-stop hue ramp. `ParticleAnimatingHue` adds both.

### 8.2 ParticleLit

`ParticleLit` is the lit particle base.

Textures: `diffuseMap`, `rampLightMap`, `zPrePassDepthTexture`, and optionally the light illumination and falloff maps.

Uniforms: `ParticleParams0`, `ParticleParams1`, `SoftParticleParams`, `diffuseLightColor`, fog, and bloom.

Math:

```
lit = tex2D(rampLightMap, float2(NdotL * 0.5 + 0.5, 0.5))
lit = lit * diffuseLightColor * ParticleParams0.x * ParticleParams0.y
colour = tex.rgb * vertex_colour * lit
```

The soft-particle fade and fog are the same as `Particle`. `ParticleLitAnimating`, `ParticleLitHue`, and `ParticleLitAnimatingHue` add flipbook and hue.

### 8.3 ParticleSecondTexture

`ParticleSecondTexture` composites two particle textures.

Textures: `particleTexture2`, `diffuseMap`, `rampLightMap`, and the depth texture.

Math:

```
maskA = tex2D(particleTexture2, uvA)
maskB = tex2D(particleTexture2, uvB)
mask = lerp(maskA, maskB, flipbook_t)
clip(mask.r - vertex_alpha)
tex = tex2D(diffuseMap, uv)
colour = tex.rgb * vertex_colour * lit
```

The second texture acts as an erosion mask. The effect supports the optional hue ramp and the same soft-particle fade.

### 8.4 BlasterBolt

`BlasterBolt` draws the bolt core.

Textures: `diffuseMap`.

Uniforms: `ParticleHue0` through `ParticleHue2`, `bloomMaterialParams`, fog, and `DiffuseTextureAlphaMax`.

Math:

```
tex = tex2D(diffuseMap, uv)
clip(tex.a * vertex_alpha - 1/128)
luma = dot(tex.rgb, float3(0.33, 0.34, 0.33))
hue = ramp3(luma, ParticleHue0, ParticleHue1, ParticleHue2)
out = tex.rgb * hue * bloomMaterialParams.y
out = lerp(fog_colour, out, fog_amount)
```

The three-stop ramp is piecewise linear, with each stop position in the `.w` channel.

### 8.5 ColorTex and ColorTexParticleHue

`ColorTex` is the simplest particle shader.

```
oC0 = tex2D(diffuseMap, uv) * vertex_colour
```

`ColorTexParticleHue` adds the hue ramp.

```
luma = dot(tex, float3(0.33, 0.33, 0.34))
hue = ramp3(luma, ParticleHue0, ParticleHue1, ParticleHue2)
oC0 = float4(hue, tex.a) * vertex_colour
```

### 8.6 DiffuseFlat and DiffuseFlatHueable

`DiffuseFlat` draws an unlit textured quad.

```
tex = tex2D(diffuseMap, uv)
clip(tex.a * diffuseFlatColorProp.w - AlphaRef)
oC0.rgb = tex.rgb * diffuseFlatColorProp.rgb
oC0.w = tex.a * diffuseFlatColorProp.w * alphaAsBloomAmount.y
```

`DiffuseFlatHueable` replaces the tint with the hue ramp. It computes the hue from the vertex colour or the texture luma and blends `ParticleHue0` to `ParticleHue2`.

### 8.7 EmissiveOnly

`EmissiveOnly` draws the emissive term with fog fading.

```
tex = tex2D(diffuseMap, uv)
clip(dot(tex.rgb, (0.299, 0.587, 0.114)) - tex.a / 128 - 1 / 128)
fade = saturate(1.4 - fog_amount)
oC0.rgb = tex.rgb * diffuseFlatColorProp.rgb * fade * saturate(bloomMaterialParams.x + 0.5 * bloomMaterialParams.y)
```

The `#emissive` permutation writes the bloom colour to the second output.

### 8.8 FlatShade and ColorBlend

Both effects are a pure pass-through of the vertex colour.

```
oC0 = vertex_colour
```

`ColorBlend` is used by UI and map overlays. `FlatShade` is used by debug and collision geometry.

### 8.9 NoShadeTex and NoShadeTexFogged

`NoShadeTex` draws an unlit texture with alpha test.

```
tex = tex2D(diffuseMap, uv)
clip(tex.a - AlphaRef)
oC0.rgb = tex.rgb
oC0.w = 0
```

Some permutations also sample `materialMaskMap` and `terrainColorMap` and multiply the result by the mask. The fogged variant blends to the fog colour.

`NoShadeTexFogged` always blends to the two-colour fog.

```
oC0.rgb = saturate(lerp(tex.rgb, fog_colour, fog_amount) + minReturnColor)
oC0.w = 1
```

The same math draws the materials that multiply and the ones that add. A distant stain therefore multiplies the floor by the fog colour. The shader has no alpha test and no tint.

Some permutations multiply the fogged color by `materialMaskMap` and `terrainColorMap`. These are used for distant terrain cards.

### 8.10 OpacityFade and TexAlpha

`TexAlpha` draws the diffuse texture with the fog.

```
tex = tex2D(diffuseMap, uv)
oC0.rgb = lerp(tex.rgb, fog_colour, fog_amount)
oC0.w = min(tex.a, DiffuseTextureAlphaMax)
```

`OpacityFade` is the same but adds the distance fade uniform `opacityFadeMinDistance`, `opacityFadeMaxDistance`, `opacityFadeMinOpacity`, and `opacityFadeMaxOpacity`. The alpha is `lerp(min_opacity, max_opacity, saturate((distance - min_distance) / (max_distance - min_distance)))`.

### 8.11 AnimatedVFX

`AnimatedVFX` is the three-layer animated effect material.

Textures: `diffuseMap`, `rotationMap1`, `animatedTexture1`, and `animatedTexture2`.

Uniforms per layer: `Layer1HSLA`, `Layer1Pan`, `Layer1Rot`, `Layer1Tile`, `Layer1TintDistortionStrength`, `Layer1TintOnly`, `Layer1AlphaInvert`, `Layer1IgnoreAlpha`, and the layer 2 and layer 3 equivalents. Global uniforms are `DistortionEnable`, `DistortionPan`, `DistortionRot`, `FresnelEnable`, `FresnelParams`, `LayerBlendModes`, `FresnelBlendModes`, `TextureProjectionModes`, and `CrossFadeBlend`.

Those uniforms are material inputs under the same names. Eight materials from the install carry `TextureProjectionModes`, `LayerBlendModes`, `FresnelBlendModes`, `FresnelParams`, `FogEnable` and `SoftParticleParams` under those names. They set `TextureProjectionModes` to `1,1,1,1`, to `3,3,3,3`, or to values that mix 1 and 5, so modes 1, 3 and 5 are the ones an artist authors. They set `LayerBlendModes` to rows 1, 2, 4 and 5, and `FresnelBlendModes` to colour rows 1, 4 and 5 with alpha rows 0 and 1. `FresnelParams` runs from `0,0.35,0.9,0` to `0,1,1,0`. Every one of them sets `SoftParticleParams` to `0,0.03,2,0`, which leaves their soft-particle path off.

The vertex programs carry no preshader. They transform the position, the normal and the camera vector and pass the texture coordinates through, so all animation is computed in the pixel preshader.

The pixel preshader builds the per-layer animation:

```
pan   = clock * (LayerPan.z, -LayerPan.w)
angle = frac(LayerRot.w * clock + LayerRot.z / 360 + 0.5) * 2*pi - pi
```

`LayerRot.w` is degrees per second and `LayerRot.z` is a phase in degrees. The sine and cosine pair is stored per layer.

The hue phase produces a rotation basis:

```
angle = frac(LayerHSLA.x + 0.5) * 2*pi - pi
k     = (1 - cos) / 3
row   = (cos + k, sin * 0.57735 + k, -sin * 0.57735 + k)
```

The pixel stage reads the time from `ClockRandomOffset`, not from `Clock`.

Math per layer:

```
uv = rotate(base_uv - rot.xy, angle) * tile.xy + rot.xy
uv += (pan.x, -pan.y)
if (DistortionEnable) uv += normal.xy * strength
tex = tex2D(animatedTextureN, uv)
luma = dot(tex.rgb, (0.299, 0.587, 0.114))
tex.rgb = hueRotate(lerp(luma, tex.rgb, hsla.y)) * hsla.z
alpha = saturate(alpha * hsla.w)
```

### Projection modes

Each component of `TextureProjectionModes` selects one coordinate set: `.w` the distortion map, `.x` layer 1, `.y` layer 2 and `.z` layer 3. The value is floored to an integer mode.

- Modes 0 and 1 use the sprite UV unchanged.
- Mode 2 measures the sprite UV about its centre: `u = length(uv - 0.5)` and `v = frac(atan2(q.y, q.x) / (2*pi))` for `q = uv - 0.5`. The radius reaches 0.5 at the sprite corner.
- Mode 3 projects cylindrically about the object origin: `u = frac(atan2(p.z, p.x) / (2*pi))` and `v = -10 * p.y`, where `p` is the world position minus the object origin.
- Mode 4 reflects the view vector about the normal, `R = 2 * (N.V) * N - V`, and uses its longitude and latitude: `u = (atan2(R.z, R.x) + pi) / (2*pi)` and `v = asin(R.y) / pi`.
- Mode 5 projects the object-space position along the axis the normal does not dominate. The weights are `n^64 / (n.x^64 + n.y^64 + n.z^64)`, so the dominant axis takes 1 and the others fall to 0, and the projection switches planes near the 45-degree marks. The two projections along the dominant axis are blended by the second weight, with the position scaled by ten and the normal's sign choosing the tile. The result is world-anchored, so a layer with mode 5 stays put while a sprite layer scrolls.

Materials author modes 1, 3 and 5. One lava material sets mode 3 on all four selectors, and two others set mode 5 on layers 2 and 3, one of them on the distortion map as well.

The order of the tests is fixed. Layer 1 tests mode 2 first, then mode 3, then falls into a block that tests mode 5 and mode 4 and keeps the sprite UV otherwise. The distortion map uses the same tests and constants.

### Blend rows

Each blend step takes two rows of seven from the `blendModes` array, one for colour and one for alpha. The selector is floored and compared against 0 through 6. A value outside that range matches no row and leaves every coefficient at zero.

```
base = lerp(row.x, 1 - a, row.w)
lay  = lerp(row.y, a, row.w)
out  = saturate(base * dst + lay * src + row.z * dst * src)
```

`row.w` chooses between alpha blending when it is 1 and the fixed constants `row.x` and `row.y` when it is 0. Alpha uses its own row: `out = saturate(aDst * x + aSrc * y + aDst * aSrc * z)`.

Layer 2 takes its colour row from `LayerBlendModes.x` and its alpha row from `.y`. Layer 3 uses `.z` and `.w`. The Fresnel stage uses `FresnelBlendModes.x` and `.y`.

The material carries only the row index. The seven rows are the default value of the effect's own `blendModes` parameter, held in the shader bundle, and they are identical in every permutation.

| Row | Coefficients | Blend |
| --- | --- | --- |
| 0 | 1,0,0,0 | keeps the destination |
| 1 | 1,0,0,1 | source over destination by alpha |
| 2 | 1,1,0,0 | adds the source |
| 3 | 1,-1,0,0 | subtracts the source |
| 4 | 0,0,1,0 | multiplies the destination by the source |
| 5 | 0,0,2,0 | multiplies by twice the source |
| 6 | 0,1,0,0 | replaces the destination |

Row 1 sets `.w`, which selects alpha blending over the fixed constants. The alpha channel reads the same rows through `.x`, `.y` and `.z`, so rows 0 and 1 both keep the destination alpha.

### Fresnel

```
f = saturate(pow((1 + FresnelParams.x - |dot(N, V)|) / (FresnelParams.z - FresnelParams.x), FresnelParams.y))
tint = animFresnelHue0 + f * (animFresnelHue1 - animFresnelHue0)
```

The stage is a rim. `f` rises as the surface turns away from the viewer, and `FresnelParams.y` shapes the ramp. `FresnelParams.x` sets where the numerator starts and `.z` sets the span it divides by.

When the material samples a distortion map, the view vector is replaced by `normalize(V + FresnelParams.w * D)`, where `D` is the distortion vector read from that map. With no distortion map the shader uses `V` alone, so `.w` only matters on a material that names a distortion map.

The tint is blended over the layer result with the Fresnel rows, and its alpha is the layer alpha. The final result is fogged unless the effect is set to unlit overlay mode. The alpha is clamped to `DiffuseTextureAlphaMax` and multiplied by the bloom amount.

`AnimatedVFXAlphaBlend` uses the alpha-blend layer compositing. `AnimatedVFXHueable` adds the particle hue ramp. `AnimatedVFXAlphaBlendHueable` adds both.

### 8.12 AnimatedUV and AnimatedFlipbook

`AnimatedUV` rotates and scrolls up to three UV sets on the CPU before the draw. The vertex preshader computes one clock value:

```
t = (Clock.x - ClockRandomOffset.x) * usesUniformClock.x + ClockRandomOffset.x
```

When `usesUniformClock` is 1, `t` is the scene clock. When it is 0, `t` is a fixed per-instance offset, so the texture stops animating and holds its phase.

For each texture set the preshader computes a rotation angle in radians:

```
angle = frac(t * animTexRotationSpeed_i.x / (2*pi) + 0.5) * 2*pi - pi
```

The `+ 0.5` moves the wrap point so the angle is continuous through zero. The preshader stores `sin(angle)` and `cos(angle)` and the scroll offset `t * animTexUVScrollSpeed_i.xy`.

The vertex shader maps each UV set with the pivot, the rotation and the scroll:

```
u' = cos*(u - px) - sin*(v - py) + px + scroll.x
v' = sin*(u - px) + cos*(v - py) + py + scroll.y
```

`AnimatedFlipbook` computes a normalized frame position on the CPU. Let `N = ceil(columns * rows)` and let `fps = AnimatedFlipbookParams.w`. When range filtering is off, the first frame is 0 and the span is `N`. When it is on, the first frame is `FlipbookFilterRangeBegin` and the span is `FlipbookFilterRangeEnd - FlipbookFilterRangeBegin + 1`. On the looping path the frame position is:

```
p = frac(((Clock.x - FlipbookRenderStartTime.x) * fps + FlipbookStartFrame.x + N - 1) / span)
```

The `N - 1` means a flipbook with no start frame begins one frame before zero and wraps to the last frame. `FlipbookStartFrame` shifts the start. `FlipbookRenderStartTime` delays it. The vertex shader writes `p` to the flipbook interpolator, and the `_no_variablefps` and `_with_variablefps` techniques differ only in whether they use the plain value or the crossfade pair.

Without looping the time is clamped before the mapping. With `A = (Clock.x - FlipbookRenderStartTime.x) + (firstFrame - 1)/fps`, the value is capped at `(span - 1)/fps` and not capped from below, so a clock before the start runs the frames backwards. The frame count `frames = A * fps` therefore never reaches `span`, and `p = frac(frames / span)` holds the last frame instead of wrapping to the first.

The second output is a per-instance phase, written for the `_with_variablefps` path. It is a hash of the whole frame number: `a = frac(floor(frames) * 0.1031)`, `hash = frac(2 * ((a + 33.33) * a)^2)`, and the output is `frac(hash + InstanceSpecificRngSeed.x)`. `AnimatedFlipbookParams.z` acts as a switch rather than a value. When its magnitude floors to 3, the output becomes a seed-independent coordinate in place of the hash, and every other value leaves the hash in place.

The pixel shader turns `p` back into an atlas tile:

```
cell = p * (span / N) + firstFrame / N
frame = floor(cell * N)
col = (frame / N) * columns
row = cell * rows
uv = frac(local_uv) * (1/columns, 1/rows) + (col, row)
```

The crossfade path uses the hash above to offset the next tile. `CrossFadeBlend` enables the second texture fetch and the blend between the two frames.

The `AlphaBlend` variants composite with source alpha. The `Hueable` variants replace the tint with the three-stop particle hue ramp.

### 8.13 Distortion

`Distortion` refracts the scene buffer.

Textures: `diffuseMap`, `diffuseMap2`, `animatedTexture2`, `backBuffer`, `zPrePassDepthTexture`, and `fresnelGradient`.

Uniforms: `animFresnelHue0`, `DiffuseTextureAlphaMax`, `diffuseFlatColorProp`, and `uvscale`.

Math:

```
mask = tex2D(diffuseMap, uv)
flow = tex2D(diffuseMap2, uv * uvscale)
offset = flow.rg * 0.05
scene = tex2D(backBuffer, screen_uv + offset)
fresnel = tex2D(fresnelGradient, saturate(dot(N, V)))
alpha = saturate(fresnel * animFresnelHue0 + 0.5)
colour = lerp(mask.rgb, scene.rgb, alpha) * diffuseFlatColorProp
```

The depth texture is sampled at three offsets to smooth the refraction at silhouettes. The result is alpha-clamped to `DiffuseTextureAlphaMax`.

### 8.14 SDFTransition

`SDFTransition` blends two diffuse textures through a signed-distance mask.

Textures: `animatedTexture1` (the SDF), `diffuseMap`, and `diffuseMap2`.

Uniforms: `SDFTransitionParams`, `SDFTransitionKeys`, `CrossFadeBlend`, and `diffuseFlatColorProp`.

Math:

```
cycle = time / SDFTransitionParams.x
v = saturate(cycle) when SDFTransitionParams.y is 1, and frac(cycle) when it is 2 or 3
v = clamp(v, SDFTransitionKeys.x, SDFTransitionKeys.z)
v = 1 - v when SDFTransitionParams.y is 3 and floor(cycle) is odd
edge = 1 - lerp(SDFTransitionKeys.y, SDFTransitionKeys.w, v)
sdf = tex2D(animatedTexture1, uv).g
d = (sdf - edge) / SDFTransitionParams.z
soft = saturate(d)
hard = saturate(abs(d))
t = lerp(soft, hard, SDFTransitionParams.w)
colour = lerp(tex2D(diffuseMap, uv), tex2D(diffuseMap2, uv), t)
colour = colour * diffuseFlatColorProp
```

The effect alpha-tests the result and applies the two-colour fog.

`SDFTransitionAlphaBlend` uses the same mask but composites with source alpha. The `Hueable` variants add the three-stop particle hue ramp to the blended colour.

## 9. Cloud and fog-of-war effects

### 9.1 Cloud and CloudHueable

`Cloud` draws the dynamic cloud layer.

Textures: `diffuseMap` sampled six times, `animatedTexture2`, and `rampLightMap`.

Uniforms: `cloudParams1` through `cloudParams4`, `diffuseLightColor`, and the standard fog.

Math:

```
cloudUV = (scrollingOffsetParams + world.xzxz) * scale
cloudUV = frac(cloudUV / 16) * 16
shape = 0
for each of six taps:
    shape += tex2D(diffuseMap, cloudUV + tap_offset)
shape /= 6
light = tex2Dlod(rampLightMap, ...)
density = saturate(shape * cloudParams4.x + cloudParams4.y)
edge = 0.5 - density
out.rgb = edge * cloudParams3.z + light.rgb
out.w = density
oC1 = float4(1, 1, 1, 0)
```

The six taps use the cloud offset and the wind offsets. The hueable variant replaces the diffuse tint with the hue ramp.

### 9.2 FowHex

`FowHex` draws the hex-grid fog of war.

```
uv = texcoord0.xy * float2(0.5, -0.5) + 0.5
tex = tex2D(diffuseMap, uv)
tex.w = tex.w * texcoord0.w
luma = dot(tex, float3(0.3, 0.3, 0.75))
oC0 = float4(luma, luma, luma, tex.w * 0.75)
```

The shader is unlit and has no uniforms beyond the texture.

## 10. Projection effects

The eleven projection effects share one vertex layout and one pass structure.

### 10.1 Vertex layout

The vertex shader writes eight texture coordinates.

- `texcoord0` is the world normal in layer 0 projector space.
- `texcoord1` is the world position in layer 0 projector space, remapped to `-1..1`.
- `texcoord2` is the view vector in layer 0 projector space.
- `texcoord3` is the normal in layer 1 projector space.
- `texcoord4` is the position in layer 1 projector space, remapped to `-1..1`.
- `texcoord5` is the view vector in layer 1 projector space.
- `texcoord6` and `texcoord7` hold the world position and normal for the static-cube lookup.

The CPU preset computes four values before the draw. It computes the reciprocal of `projectorScale` and uses it to map the object position and normal into the `-1..1` projector box. It takes the second component of each `lightInv` vector to form the world direction that maps to light-space Y. It builds the planar vertical axis as `(0, 1/projectorScale.y, 0)`. Finally it computes the sine and cosine of `CameraAngles.y` with the same wrap as `AnimatedUV`, and the vertex shader uses that pair to rotate the leaf-angle frame so the projected foliage pattern follows the camera yaw.

### 10.2 Common pixel terms

The box term feathers the outer quarter of the projector bounds.

```
box = prod(saturate(abs(local.xyz) * -4 + 4))
```

The Fresnel term is a linear blend from the edge value to the facing value.

```
f = saturate(dot(normalize(normal), normalize(view)) * (facing - edge) + edge)
```

The angle term uses the surface normal against the projection axis.

```
nz = twoSided ? abs(n.z) : n.z
angle = saturate((nz - falloff.y) * rcp((falloff.x - falloff.y) + 0.0001))
```

The hue ramp is a four-stop piecewise linear ramp driven by the texture luminance.

### 10.3 Layer variants

`Projection_UV` uses one planar layer. The UV is the projected position scaled by the tile rate, then offset.

`Projection_Cylinder` uses one cylindrical layer. The U coordinate is the angle around the projection axis, and the V coordinate is the height.

`Projection_Cube` uses one cube layer. The layer selects the face from the dominant normal axis.

`Projection_StaticCube` uses one static cube layer with the triplanar lookup.

`Projection_Dual_Planar_ADD`, `_ALPHABLEND`, and `_MULT` use two planar layers. Layer 0 is planar, layer 1 is planar, and the two are combined with the blend named in the effect: add, alpha blend, or multiply.

`Projection_StaticCube_Planar_ADD`, `_ALPHABLEND`, and `_MULT` use a triplanar static cube for layer 0 and a planar layer for layer 1.

`AdditiveProjection` uses one planar layer and adds it to the scene with the additive blend. The alpha scales the colour it adds.

Each layer carries a colour and an alpha. The alpha is the texture alpha times the layer colour alpha times the layer's geometric weight, which is the edge box, the normal falloff and the angle falloff multiplied. The colour carries the layer intensity. In the `_ADD` and `_ALPHABLEND` variants the colour carries the geometric weight as well. In the `_MULT` variants and the single-layer effects only the alpha carries it.

The `_ADD` variants add the two weighted layers, alpha included, and clip when the summed luminance is below `1/128`:

```
out  = layer0 + layer1
clip = luminance(out) < 1/128
```

The `_ALPHABLEND` variants draw layer 1 over the weighted layer 0 by layer 1's weighted alpha, in colour and in alpha:

```
a1    = alpha1 * weight1
out   = layer0 * (1 - a1) + layer1 * a1
out.a = alpha0 * (1 - a1) + a1
clip  = out.a < 1/128
```

The `_MULT` variants multiply the two weighted layers, alpha included:

```
out   = layer0 * layer1
out.a = alpha0 * alpha1
clip  = out.a < 1/128
```

The discard test therefore belongs to the variant, not to the draw's blend state. Both `_ADD` variants clip on luminance. The other two clip on alpha, and so do the single-layer projection effects, including `AdditiveProjection`.

The draw's blend state comes from the projector's projection type, which is either additive or alpha blend. An additive projector draws with a source factor of source alpha and a destination factor of one, so its shader alpha scales the colour it adds. A two-layer additive projector is therefore weighted twice, once in the colour and once in the alpha. An alpha-blend projector draws with a source factor of source alpha and a destination factor of inverse source alpha. The per-layer blend field only chooses which effect variant runs, so the type and the layer blend are two separate settings.

## 11. Depth, shadow, and debug effects

### 11.1 ZPrepass

`ZPrepass` writes a packed depth value and a depth-of-field focus value. It has four variants.

`ZPrepass` and `ZPrepass_invPackedAlpha` pack the view depth into three 8-bit channels as a 24-bit fixed-point value.

```
v = view_depth
x = v * 12.8
y = v * 3276.8
z = v * 838861
if (v * 0.05 - 1 >= 0) { x = 256; y = 65536; z = 16777216; }
ix = floor(x); iy = floor(y); iz = floor(z)
oC0.rgb = pack_fixed24(ix, iy, iz)
oC0.w = dof_focus_value
```

The three scale factors are the byte place values, so the depth keeps about 24 bits over the view range. `ZPrepass_invPackedAlpha` stores the same value with the channel order reversed. `ZPrepass_AtlasBody` and `ZPrepass_AtlasHead` first alpha-test the atlas texture and then pack the same depth.

The depth-of-field alpha is `saturate((v - dofFocusRanges.x) * dofFocusRanges.yz)` and then `dot(dofFocusRanges.w, that)`. This value is the focus input to the depth-of-field pass.

### 11.2 ShadowMap

`ShadowMap` is a depth-only shadow pass with optional alpha test.

```
clip(tex.a - AlphaRef)
oC0 = constant_depth_colour
```

The vertex shader writes the light-space position. `ShadowMap_AtlasBody` uses the atlas UV and the atlas alpha test. `ShadowMap_invPackedAlpha` uses the inverted packed alpha for foliage and hair cards.

### 11.3 BlobShadow

`BlobShadow` draws the contact shadow under characters.

```
d = saturate(1 - radial_distance)
alpha = pow(d, 1.34) * 0.39 * diffuseLightColor.w * texcoord0.z
clip(alpha - 1/128)
oC0 = float4(0, 0, 0, alpha)
```

The blob is a radial falloff multiplied by the light colour alpha and the vertex alpha.

### 11.4 WireFrame and WireFrameDepthFade

`WireFrame` draws a constant colour from `wireframeColor`. The vertex shader transforms the position and passes the vertex colour. The pixel shader outputs `wireframeColor`.

`WireFrameDepthFade` adds `fadeFactor` and fades the lines with view distance.

```
alpha = saturate((fadeFactor.z - view_z) * fadeFactor.w)
oC0 = float4(wireframeColor.rgb, wireframeColor.a * alpha)
```

### 11.5 CollisionDebug

`CollisionDebug` draws collision geometry with the ramp light and the fog.

```
lit = tex2D(rampLightMap, ...) * diffuseLightColor
out = lerp(lit, fog_colour, fog_amount) * 0.8
```

The shader has no texture and no specular. It is used by the collision display mode.

### 11.6 VisTerrain, VisInfluenceBrush, VisHighResBrush

These effects draw the terrain-visibility and influence-brush debug views. They read the material mask alpha, convert it to an integer layer, and map the layer index to a debug colour.

```
v = tex2D(materialMaskMap, uv).w * 255
i = frac(v)
base = v - i
```

The shader then compares the integer against the layer thresholds `224`, `160`, `128`, `64`, `32` and selects one of five debug colours. `VisInfluenceBrush` and `VisHighResBrush` use the same decode on the brush mask. The colour output can be forced to a constant when the debug toggle is set.

## 12. Post-processing effects

### 12.1 BloomBlurPass

`BloomBlurPass` is a seven-tap separable blur.

```
sum = tex2D(src, uv) * filterTaps[0].z
for i in 1..6:
    sum += tex2D(src, uv + tap[i]) * filterTaps[i].z
oC0.rgb = sum * normalisation
oC0.w = 1
```

The tap offsets and weights come from `filterTaps`.

### 12.2 BloomComposite

`BloomComposite` combines the scene with three bloom tiers.

```
tier1 = 4-tap box average of rotationMap1
tier2 = 7-tap kernel of rotationMap2
tier3 = 12-tap wide gaussian of rotationMap2
out = scene + bloomParams.y * tier1 + bloomParams.z * tier2 + bloomParams.w * tier3
```

The offsets of both wide kernels are in texels of tier 2, which has 1/8 of the frame's height. Tier 1 has 1/4 of it and tier 3 has 1/16. The 7-tap kernel takes 0.30 at the centre, 0.15 at (±2, 0) and 0.10 at (±1, ±2). The 12-tap kernel takes 0.035714 at (±12, 0) and (±8, ±2), 0.107142 at (±4, ±2) and 0.178574 at (0, ±2), so it spreads far to the sides and little up and down. The blur passes use the same seven taps, in texels of the picture they read. The runtime tier weights are `bloom_intensity * (0.2, 0.6, 0.7)`, not the effect defaults.

Some permutations add FXAA before the composite and a colour LUT after it. The LUT sample is `rgb * 0.96875 + 0.015625`.

### 12.3 ColorLUTRemap

`ColorLUTRemap` samples a 32x32x32 3D LUT.

```
rgb = tex2D(scene, uv).rgb
rgb = rgb * 0.96875 + 0.015625
oC0.rgb = tex3D(lut, rgb).rgb
```

The FXAA variant computes the edge blend from luma with weights `(0.299, 0.587, 0.114)` before the LUT lookup.

### 12.4 SSAOMaterial

`SSAOMaterial` computes screen-space occlusion from the depth buffer. It samples the depth texture many times around each pixel and compares the sample depth against a hemisphere kernel.

The shader seeds a random rotation from the pixel position:

```
r = frac(sin(dot(uv, float2(12.9898, 78.233))) * 43758.5)
angle = r * 6.28319 - 3.14159
```

It then evaluates a rotated kernel that makes 33 depth samples in the base pass. The kernel vectors are fixed constants in the shader and the rotation comes from the pixel hash above. The result is `1 - occlusion`. The effect has only the depth texture bound as `diffuseMap`, so the sampler name is generic.

`SSAOBlurMaterial` is a separable blur with a horizontal and a vertical pass. Each pass takes 14 taps and writes the blurred occlusion.

Not every surface receives the occlusion.

- `Uber`, `Rock`, `UberEnvBlend`, `UberHueable`, `UberScrolling` and the character effects except `Eye` read the blurred texture in their `_ssao` techniques.
- Terrain does not receive it. The `heightmap_ssao` techniques of `Uber` and `TerrainAntiTile` bind no occlusion texture. They differ from `heightmap` in one way, which is that the scrolling cloud mask never goes below 0.1.
- `Ice`, `Vegetation`, `VegetationHighQuality` and `Grass` do not receive it. They have no `_ssao` technique, and none of their pixel shaders reads the occlusion texture.

Terrain still darkens the objects that stand on it, because the depth pass has a `heightmap` technique.

### 12.5 GaussianBlur and GaussianEdgeBlur

`GaussianBlur` is a 31-tap separable gaussian. The tap offsets are in `gaussianTexels` and the weights are in `gaussianKernel[0..30]`. Each tap is applied only when its enable constant is set.

`GaussianEdgeBlur` computes the gaussian but keeps the original pixel when the blurred pixel is fully transparent. This preserves hard edges during the blur.

### 12.6 HorizontalBlur and VerticalBlur

These are fixed five-tap blurs.

```
HorizontalBlur: taps at -1, -0.25, 0, +0.25, +1 texels with weights 0.1, 0.2, 0.4, 0.2, 0.1
VerticalBlur:   the same taps on the vertical axis
```

### 12.7 RTCopy

`RTCopy` is a plain copy.

```
oC0 = tex2D(diffuseMap, uv)
```

It is used to copy a render target into the bloom chain.

### 12.8 DofFocusToAlpha, DofBlurPass0, and DofShader

`DofFocusToAlpha` works out how far each pixel is out of focus. Depths and ranges are in units of ten metres.

```
beyond = saturate((depth - focus) / far_range)
before = saturate((focus - depth) / near_range)
amount = (beyond + before) * blur_max
```

The empty sky gets `blur_max`.

`DofBlurPass0` is a seven-tap blur. It runs twice. The first pass blurs the sharp scene into a small level, and the second pass blurs that level again into a smaller one. Bright taps weigh more. A tap that is clearly sharper than the centre weighs almost nothing, so a sharp face does not smear into the background behind it.

```
bright = 0.5 * (r + g + b) + 0.5
spread = saturate(tap_amount / centre_amount - 0.75) * 4 + 0.01
weight = bright^2 * spread^2          (the centre tap uses 3.0603 * bright^2)
normalise by the weight sum
```

`DofShader` mixes the sharp picture and both levels. Up to an amount of 0.5 it mixes the sharp picture with the first level by `amount * 2`. Above 0.5 it mixes the first level with the second by `amount * 2 - 1`.

### 12.9 PostAccumBlend

`PostAccumBlend` accumulates motion trails into the scene buffer.

```
scene = tex2D(diffuseMap, uv)
accum = tex2D(backBuffer, uv)
oC0 = lerp(scene, accum, accumFactor)
```

The `accumFactor` is the trail decay set by `EnableAccumTrails`.

### 12.10 ColorBlend

`ColorBlend` writes the vertex colour. It is used by map overlays and UI quads.

## 13. Map effects

### 13.1 MapGradient

`MapGradient` draws the map elevation gradient.

```
uv = texcoord0.xy * float2(0.5, -0.5) + 0.5
h = saturate(1 - texcoord0.z)
oC0.rgb = h * fogTint + FogColor0.rgb
oC0.w = (1 / h) * tex2D(diffuseMap, uv).r
```

The gradient colour comes from `FogColor0` and the texture.

### 13.2 MapGridLines

`MapGridLines` draws the map grid.

```
delta = abs(fract(uv) - 0.5)
line = max(delta.x, delta.y)
mask = (line > 0.5) ? 0 : max(delta.x, delta.y) * 0.5
oC0.w = (MapMinorGrid < 0) ? mask : 0
oC0.rgb = MapGridColour
```

The two grid maps select the minor and major line colours.

## 14. Minspec variants

The `minspec_` prefix compiles the same effect with lower cost. The differences are these.

- The shadow PCF uses a single 3x3 kernel instead of the rotated 3x3 plus wide taps.
- The specular exponent is computed with a cheaper approximation where the effect allows it.
- The environment reflection uses one mip level instead of the gloss-driven mip.
- The particle soft fade uses one depth tap instead of three.
- The SSAO kernel uses 8 taps instead of 14.
- The character shaders drop the wrinkle and the second normal map.

The material model and the uniform names are unchanged, so the same material definition can select either set.

## 15. Debug variants

The `debug_` prefix draws debug views. The debug flags `DebugFlag0` through `DebugFlag7`, `DSMShowPostHue`, `DSMShowComponentEnum`, `DSMForcePaletteMask`, `DSMForceMetallicMask`, and `DSMForceEnvMapMask` select the view.

- `DebugFlag0` shows the unlit albedo.
- `DebugFlag1` shows the world normal.
- `DebugFlag2` shows the tangent-space normal.
- `DebugFlag3` shows the gloss and specular power.
- `DebugFlag4` shows the shadow term.
- `DebugFlag5` shows the ramp light.
- `DebugFlag6` shows the environment reflection.
- `DebugFlag7` shows the emissive and bloom mask.

The debug effects use the same geometry and texture inputs as the normal effects, so they are useful for comparing a reimplementation against the client.

## 16. Uniform semantics

The following table lists the uniform groups and what produces them at runtime.

| Group | Uniforms | Producer |
| --- | --- | --- |
| Camera and transforms | `world`, `worldInverse`, `worldTranspose`, `worldInvTranspose`, `wvp`, `viewProj`, `viewInv`, `unmanipulatedWVP`, `unmanipulatedViewProj`, `cameraPos` | The object and camera transforms. |
| Fog | `FogColor0`, `FogColor1`, `FogColorRange`, `FogColorSky`, `FogParams0`, `FogParams1`, `IsTwoColorFog`, `FogSkyboxAmbient`, `FogEnable` | The environment scheme. |
| Directional light | `diffuseLightColor`, `lightDirectional`, `pointLight01_Dir`, `lightRadius`, `lightDirModifier` | The environment scheme and the key light. |
| Local lights | `lightIlluminationMap`, `lightFalloffMap`, `lightInv_x` through `lightInv_w`, `IsBoxLight`, `minShadowValue` | The active light node. |
| CSS lighting | `cssAmbientDirection`, `cssAmbientColor`, `cssKeyLightDirection`, `cssKeyLightColor` | The character-select or cutscene lighting override. |
| Shadows | `shadowMap`, `shadowIDTexture`, `shadowMapSize`, `shadowMapPixelSizes`, `cascadeScale`, `cascadeAdjust`, `cascadeAdjustScale`, `cascadeEyeSpaceDepths`, `cascadeEyeSpaceBands`, `shadowDitherOffsetX`, `shadowDitherOffsetY`, `shadowDitherCinematicMutiplier`, `shadowMapID`, `shadowMapIDSet`, `SampleShadows`, `DisableSelfShadowing`, `shadowMapCorner`, `minShadowValue` | The shadow phases. |
| Environment map | `environmentMap`, `environmentMapOverride`, `reflectionIntensity`, `reflectionBlurIntensity`, `reflectionSpecInfluence`, `reflectionContrast` | The environment scheme and the room reflection probe. |
| Character | `BoneMatrixPalette`, `BoneMatrixRotations`, `BoneMatrixTranslations`, `paletteMap`, `paletteMaskMap`, `designerHueMap`, `playerHueMap`, `complexionMap`, `facepaintMap`, `ageMap`, `animatedWrinkleMap`, `animatedWrinkleMask`, `fleshBrightness`, `flushTone`, `skinDetailSmoothing` | The character appearance data. |
| Terrain | `materialMaskMap`, `terrainColorMap`, `terrainNodeScale`, `terrainMaskScale`, `terrainMaskOffset`, `clipmapSize`, `blendRangeInner`, `blendRangeOuter`, `terrainClipDistanceSquared`, `terrainAlphaRef`, `usedLayers` | The terrain node and the environment material. |
| Vegetation | `WindMatrices`, `WindMatrixOffset`, `LeafAngles`, `LeafAngleScalars`, `BillboardScale`, `BillboardTexCoords`, `BillboardAlphaRef`, `BillboardScaleMatrix`, `BillboardNormals`, `BillboardTangents`, `BillboardBinormals`, `BillboardFadeOut`, `BillboardCount`, `RightVector`, `UpVector`, `vegetationParams1`, `vegetationParams2` | The vegetation node and the wind simulation. |
| Water | `waterNMOffsets`, `waterParams`, `waterParams2`, `waterParams3`, `waterAlphaParams1` through `4`, `waterShallowColor`, `waterDeepColor`, `waterGlossColor`, `UsesReflection`, `WaterDepthMap`, `WaterSurfaceMap` | The water node and the environment material. |
| Projectors | `projectorScale`, `projectorFalloff`, `projectorUVTileRate0/1`, `projectorTextureHued`, `projectorHue0` through `3`, `projectorColor`, `projectorInv_x` through `w`, `projector2Falloff`, `projector2TextureHued`, `projector2Hue0` through `3`, `projectTwoSided` | The projector node. |
| Particles | `ParticleParams0`, `ParticleParams1`, `SoftParticleParams`, `SecondTextureParticleParams`, `particleBlendMode`, `ParticleHue0` through `3`, `particleFadeData`, `flipbook` parameters | The particle system. |
| Bloom and post | `bloomParams`, `bloomParams1`, `bloomSkyboxParams`, `bloomMaterialParams`, `alphaAsBloomAmount`, `dofFocusRanges`, `screenSize`, `renderTargetSize`, `filterTaps`, `gaussianKernel`, `gaussianTexels`, `colorLUT` | The post-processing chain. |
| Time | `Clock`, `ClockRandomOffset`, `ElapsedSeconds`, `usesUniformClock` | The render clock and the per-instance random offset. |

## 17. Implementation order

For a reimplementation, the highest-value order is this.

1. Shared ramp lighting, shadow term, fog, and bloom mask. Every lit effect depends on them.
2. `Uber`, `TerrainAntiTile`, and the character family. These cover most of the visible world.
3. `Particle`, `ParticleLit`, `ParticleSecondTexture`, and `BlasterBolt`. These cover combat VFX.
4. `AnimatedVFX`, `AnimatedUV`, and `AnimatedFlipbook`. These cover most ability effects.
5. `Projection_*` and `AdditiveProjection`. These cover ground telegraphs and barriers.
6. `Water`, `Waterfall`, and `Vegetation` for environment set pieces.
7. The post chain. Bloom, SSAO, depth of field, and the colour LUT.
8. `ZPrepass` and `ShadowMap`, because soft particles and shadows read their outputs.

## 18. Verification status

- The bundle structure, the 642 entries, the 1543 unique pixel shaders, and the 212 unique vertex shaders are verified by parsing the retail file.
- The per-effect technique, pass, texture, and constant lists are verified from the compiled constant tables and pass tables.
- The formulas in sections 5 through 13 describe the shipped shader behavior. The shared ramp, fog, shadow, specular, rim, and bloom formulas were already verified in `SHADER-LIGHTING-MATH-SPEC.md`.
- The `AnimatedFlipbook` clamp and hash were checked by evaluating the formulas against a grid of clocks, seeds and atlases. The hash matches `frac(2 * ((a + 33.33) * a)^2)` to six decimals, and the frame count stops at `span - 1` without looping.
- Eight `AnimatedVFX` materials placed in 40 areas were read from the install. They confirm every parameter name the decode uses and show modes 1, 3 and 5, blend rows 1, 2, 4 and 5, and Fresnel rows 0, 1, 4 and 5 in use.
- The projection modes are taken from the shipped shaders rather than inferred: 2 polar, 3 cylindrical, 4 reflection, 5 dominant-axis planar. The seven `blendModes` rows are the effect's parameter default in the bundle, identical in all 16 permutations, and each row's blend is known.
- The material samples for `UberScrolling`, `Rock` and `Garment` come from a sweep of every named area, covering 58,377 placements. `UberScrolling` appears once.
- The scrolling triple's three constants are built by 22 effect families in 534 pixel programs. `UberScrolling` is the path this document describes in detail.
- The vertex-side animation is computed in preshaders. `AnimatedUV`, `AnimatedFlipbook`, `UberScrolling`, the projector family, the character family and the particle family are covered here. `AnimatedVFX` has no vertex preshader; its animation, projection modes, blend rows and Fresnel stage are in the pixel preshader. 143 of the 212 unique vertex programs and 1475 of the 1543 pixel programs carry a preshader.
- The folded light constant is mapped for all 4518 technique rows: 202 permutations use the fold and 434 do not. The skinned and unskinned forms of one effect compute the same value.
- The screen-space occlusion kernel and the cloud six-tap pattern are described from the shipped shader behavior. The tap positions are fixed constants of each shader.
- The runtime tier weights for bloom and the runtime values for the scene uniforms come from the game's material and environment scheme data.

## 19. Effect coverage index

The bundle contains 109 base effect names. Every one is listed here with the section that decodes it. The `minspec_` and `debug_` variants use the same math as their base effect and are described in sections 14 and 15.

| Effect | Permutations | Decoded in |
| --- | --- | --- |
| `AdditiveProjection` | 2 | 10.3 |
| `AnimatedFlipbook` | 2 | 8.12 |
| `AnimatedFlipbookAlphaBlend` | 2 | 8.12 |
| `AnimatedFlipbookAlphaBlendHueable` | 2 | 8.12 |
| `AnimatedFlipbookHueable` | 2 | 8.12 |
| `AnimatedUV` | 2 | 8.12 |
| `AnimatedUVAlphaBlend` | 2 | 8.12 |
| `AnimatedUVAlphaBlendHueable` | 2 | 8.12 |
| `AnimatedUVHueable` | 2 | 8.12 |
| `AnimatedVFX` | 2 | 8.11 |
| `AnimatedVFXAlphaBlend` | 2 | 8.11 |
| `AnimatedVFXAlphaBlendHueable` | 2 | 8.11 |
| `AnimatedVFXHueable` | 2 | 8.11 |
| `AtlasBody` | 16 | 7.5 |
| `AtlasHead` | 16 | 7.5 |
| `BlasterBolt` | 2 | 8.4 |
| `BlobShadow` | 2 | 11.3 |
| `BloomBlurPass` | 2 | 12.1 |
| `BloomComposite` | 2 | 12.2 |
| `Cloud` | 2 | 9.1 |
| `CloudHueable` | 2 | 9.1 |
| `CollisionDebug` | 2 | 11.5 |
| `ColorBlend` | 2 | 8.8 |
| `ColorLUTRemap` | 2 | 12.3 |
| `ColorTex` | 2 | 8.5 |
| `ColorTexParticleHue` | 2 | 8.5 |
| `Creature` | 8 | 7.4 |
| `DiffuseFlat` | 2 | 8.6 |
| `DiffuseFlatHueable` | 2 | 8.6 |
| `Distortion` | 2 | 8.13 |
| `DofBlurPass0` | 2 | 12.8 |
| `DofFocusToAlpha` | 2 | 12.8 |
| `DofShader` | 2 | 12.8 |
| `EmissiveOnly` | 4 | 8.7 |
| `Eye` | 8 | `SHADER-LIGHTING-MATH-SPEC.md` 4.3 |
| `FlatShade` | 2 | 8.8 |
| `ForceGhost` | 2 | 7.6 |
| `FowHex` | 2 | 9.2 |
| `Garment` | 8 | `SHADER-LIGHTING-MATH-SPEC.md` 4.4 |
| `GarmentScrolling` | 8 | 7.2 |
| `GaussianBlur` | 2 | 12.5 |
| `GaussianEdgeBlur` | 2 | 12.5 |
| `Glass` | 4 | `SHADER-LIGHTING-MATH-SPEC.md` 5 |
| `Grass` | 2 | 6.7 |
| `HairC` | 4 | `SHADER-LIGHTING-MATH-SPEC.md` 4.2 |
| `HighQualityCharacter` | 8 | 7.3 |
| `Holo` | 2 | 7.7 |
| `HorizontalBlur` | 2 | 12.6 |
| `Ice` | 8 | `SHADER-LIGHTING-MATH-SPEC.md` 5 |
| `MapGradient` | 2 | 13.1 |
| `MapGridLines` | 2 | 13.2 |
| `MapWater` | 2 | 6.10 |
| `NoShadeTex` | 2 | 8.9 |
| `NoShadeTexFogged` | 2 | 8.9 |
| `OpacityFade` | 2 | 8.10 |
| `Particle` | 2 | 8.1 |
| `ParticleAnimating` | 2 | 8.1 |
| `ParticleAnimatingHue` | 2 | 8.1 |
| `ParticleHue` | 2 | 8.1 |
| `ParticleLit` | 2 | 8.2 |
| `ParticleLitAnimating` | 2 | 8.2 |
| `ParticleLitAnimatingHue` | 2 | 8.2 |
| `ParticleLitHue` | 2 | 8.2 |
| `ParticleSecondTexture` | 2 | 8.3 |
| `PostAccumBlend` | 2 | 12.9 |
| `Projection_Cube` | 2 | 10.3 |
| `Projection_Cylinder` | 2 | 10.3 |
| `Projection_Dual_Planar_ADD` | 2 | 10.3 |
| `Projection_Dual_Planar_ALPHABLEND` | 2 | 10.3 |
| `Projection_Dual_Planar_MULT` | 2 | 10.3 |
| `Projection_StaticCube` | 2 | 10.3 |
| `Projection_StaticCube_Planar_ADD` | 2 | 10.3 |
| `Projection_StaticCube_Planar_ALPHABLEND` | 2 | 10.3 |
| `Projection_StaticCube_Planar_MULT` | 2 | 10.3 |
| `Projection_UV` | 2 | 10.3 |
| `RTCopy` | 2 | 12.7 |
| `Rock` | 8 | 6.5 |
| `SDFTransition` | 2 | 8.14 |
| `SDFTransitionAlphaBlend` | 2 | 8.14 |
| `SSAOBlurMaterial` | 2 | 12.4 |
| `SSAOMaterial` | 2 | 12.4 |
| `ShadowMap` | 2 | 11.2 |
| `ShadowMap_AtlasBody` | 2 | 11.2 |
| `ShadowMap_invPackedAlpha` | 2 | 11.2 |
| `SimpleParallax` | 2 | 6.11 |
| `SkinB` | 4 | `SHADER-LIGHTING-MATH-SPEC.md` 4.1 and 7.1 |
| `Skydome` | 2 | 6.12 |
| `TerrainAntiTile` | 8 | 6.6 |
| `TexAlpha` | 2 | 8.10 |
| `Tree` | 2 | 6.7 |
| `Uber` | 8 | 6.1 and `SHADER-LIGHTING-MATH-SPEC.md` 2 and 3 |
| `UberEnvBlend` | 8 | 6.4 |
| `UberHueable` | 8 | 6.2 |
| `UberScrolling` | 8 | 6.3 |
| `Vegetation` | 2 | 6.7 |
| `VegetationHighQuality` | 4 | 6.7 |
| `VerticalBlur` | 2 | 12.6 |
| `VisHighResBrush` | 2 | 11.6 |
| `VisInfluenceBrush` | 2 | 11.6 |
| `VisTerrain` | 2 | 11.6 |
| `Water` | 4 | `SHADER-LIGHTING-MATH-SPEC.md` 5 and 6.8 |
| `Waterfall` | 4 | 6.9 |
| `WaterfallEnvOverride` | 4 | 6.9 |
| `WireFrame` | 2 | 11.4 |
| `WireFrameDepthFade` | 2 | 11.4 |
| `ZPrepass` | 2 | 11.1 |
| `ZPrepass_AtlasBody` | 2 | 11.1 |
| `ZPrepass_AtlasHead` | 2 | 11.1 |
| `ZPrepass_invPackedAlpha` | 2 | 11.1 |

## 20. Vertex shader families

The bundle holds 212 unique vertex shaders across 112 distinct input signatures. Every one uses the same Shader Model 3.0 vertex contract. A vertex shader reads the object-space position, the optional normal and tangent frame, and up to nine texture coordinate sets. It writes the clip position and the interpolators that the paired pixel shader reads.

The transform is always the same shape. The position is dotted with the four rows of `wvp`. When the shader needs a world-space frame, it also uses `world` and `worldInvTranspose`. The output position goes to `o0`. The first UV pair goes to `o1`.

The families differ in what else they bind.

- 48 vertex shaders read `BoneMatrixRotations` and `BoneMatrixTranslations`. They blend four bone influences per vertex and are used by the character, creature, atlas, and skinned effect paths.
- 47 read `LightViewProjectionMatrix`. These are the shadow-map and light-space shaders. They write the light-space position so the pixel shader can look up the shadow map.
- 83 read `lightInv_x`, `lightInv_y`, and `lightInv_z`. These build a light-space basis. The projector shaders use it to turn the vertex position into projection coordinates: `o2.xyz = normalize(lightSpacePosition) * 2 - 1`. The character shaders use it to pass the light-space view vector.
- 34 read `WindMatrices` or `WindMatrixOffset`. These are the vegetation and tree shaders. They transform each vertex by up to four wind matrices, weighted by the vertex colour and the wind weights in the UV channels.
- 21 read `terrainNodeScale`, `terrainMaskScale`, or `uvscale`. These are the heightmap, terrain, and terrain-brush shaders. They build the world position from the heightmap grid instead of from the mesh position.
- 52 read the fog constants `FogColor0`, `FogColorRange`, `FogParams0`, `FogParams1`, and `IsTwoColorFog`. They write the fog colour and density to an interpolator, so the pixel shader only adds the term. Most `minspec_` vertex shaders are in this group. The unlit exceptions are `minspec_Cloud`, `minspec_EmissiveOnly`, `minspec_NoShadeTex`, and `minspec_Water`, whose vertex shaders carry no fog constants. The full-quality Uber, atlas, and character vertex shaders also carry no fog constants, so their pixel shaders compute fog from the distance to the camera instead.
- One vertex shader has no constants at all. It is the full-screen quad passthrough: `o0 = position`, `o0.w = 1`, and `o1 = texcoord0`. The post-processing chain, `Holo`, and `RTCopy` use it.
- The `FowHex` vertex shader has its own path. It maps the hex cell with `o0.xy = fowParams.z * position.xy + fowParams.xy`, copies that to `o1.xy`, and writes the raw position to `o1.zw`.

The interpolator order is family-specific, and the per-shader census records every write. `o0` is always the clip position and `o1` is always the first UV pair. The other outputs carry the fog term, the tangent frame, the light-space vectors, and the extra UV sets in an order that the family chooses. Each of the 212 shaders fixes its own order for those writes.
