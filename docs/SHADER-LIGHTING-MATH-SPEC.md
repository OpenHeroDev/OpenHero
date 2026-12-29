# Shader Lighting and Rendering Math Specification

This specification documents the exact mathematical lighting, material, and post-processing equations required for OpenHero to match the rendering look of Star Wars: The Old Republic. All formulas operate in gamma-encoded display color space unless noted otherwise.

## 1. Tangent-Space Normal and Opacity Unpacking

All standard world, terrain, and character materials pack tangent-space normals and opacity into a single RGBA normal/rotation map (`_n.dds`):

- `n_x = tex.a * 2.0 - 1.0`
- `n_y = tex.g * 2.0 - 1.0`
- `n_z = sqrt(max(0.0, 1.0 - n_x * n_x - n_y * n_y))`
- `opacity = 1.0 - tex.r`
- Alpha test discards fragments where `opacity - AlphaRef < 0.0`.
- World normal `N = normalize(n_z * N_vert + n_x * T_vert + n_y * B_vert)`, where `B_vert = cross(N_vert, T_vert) * tangent.w`.

## 2. Base World Lighting Pass (`Uber` First Pass)

The primary directional, environment, and shadow pass computes lighting from a 2D lighting ramp texture (`rampLightMap`), Phong specular, stylized rim lighting, hemisphere sky reflection, a per-pixel dynamic contrast curve, and two-color sky-blended distance fog.

### 2.1 Ramp-Mapped Directional and Shadow Lighting

Given world normal `N`, normalized light direction `L`, and view direction `V = normalize(cameraPos - worldPos)`:

1. `NdotL = dot(N, L)`
2. Soft terminator mask: `term = saturate((NdotL + 0.1) * 6.0)`
3. Shadow factor: `shadow = shadow_pcf * term * cloud_shadow` (when shadows are disabled, `shadow = term * cloud_shadow`).
4. Sample the 2D lighting ramp at:
   - `u = NdotL * 0.484375 + 0.5` (`31/64 * NdotL + 0.5`)
   - `v = shadow * 0.5 + 0.25`
5. `ramp_col = sample_ramp(u, v).rgb * 1.05`
6. `light_boost = shadow * 0.15 * saturate(NdotL) + 0.925`
7. `base_light = ramp_col * light_boost * diffuseLightColor.rgb`

### 2.2 Character-Select / Cutscene (CSS) Fill and Key Blending

1. `css_amb = saturate(dot(N, cssAmbientDirection)) * cssAmbientColor.rgb`
2. `css_key = saturate(dot(N, cssKeyLightDirection)) * cssKeyLightColor.rgb`
3. `eff_light = base_light * cssAmbientColor.w + css_key`

When SSAO is enabled, the sampled screen-space occlusion `ao` multiplies `shadow`, `css_amb`, `css_key`, specular gloss, rim (`ao * ao`), and hemisphere sky reflection.

### 2.3 Diffuse and Phong Specular

Given diffuse map `D` and gloss map `G`:

1. `spec_shadow = saturate(shadow * 2.0 + 0.3333)`
2. `R = reflect(-L, N)`
3. `RdotV = saturate(dot(R, V))`
4. `spec_power = G.a * 63.0 + 1.0`
5. `spec_term = pow(RdotV, spec_power)`
6. `spec = eff_light * (spec_shadow * G.rgb) * spec_term`
7. `lit = D.rgb * eff_light + spec`

### 2.4 Environment Cubemap Reflection (`#envmap`)

When cubemap reflections are active:

1. `VR = reflect(-V, N)`
2. Cubemap mip level: `lod = (1.0 - saturate(G.a) * gloss_mip_scale) * 7.0`
3. Grazing Fresnel factor from `diffuse.a` (`refl_mask`) and `N.y`:
   - `f = refl_mask * saturate(N.y * 0.75 + 0.85)`
   - `f_edge = saturate(f * (1.6 - 0.6 * refl_mask))`
   - `fresnel = lerp(f_edge, f^5, saturate(dot(N, V))^2)`
4. `env_refl = saturate(env_sample * fresnel * tint * reflectionIntensity)`
5. Diffuse is attenuated by `1.0 - fresnel * diffuse_att_scale`, and `lerp(env_refl * eff_light, env_refl, shadow)` is added after hemisphere reflection.

### 2.5 Stylized Rim Light

1. `rim_gloss = saturate(dot(G.rgb, vec3(0.5))) * 0.6 + 0.15`
2. `rim_up = saturate(1.1 - N.y * N.y)`
3. `rim_fresnel = saturate((0.5 - abs(dot(N, V))) * 2.5)`
4. `rim_factor = (abs(dot(N, V)) <= 1.0) ? (rim_fresnel * rim_gloss * rim_up) : 0.0`
5. `lit = lerp(lit, eff_light * advEnviroLightingParams.y, rim_factor)`

### 2.6 Hemisphere Sky Reflection and CSS Ambient

1. `VR = reflect(-V, N)`
2. `sky_y = normalize(VR).y * 0.5 + 0.5`
3. `sky_power = G.a * 16.0 + 3.0`
4. `gloss_sat = saturate(G.rgb)`
5. `gloss_att = 1.0 - dot(gloss_sat, vec3(0.4, 0.5, 0.1)) * 0.6`
6. `lit += base_light * gloss_att * gloss_sat * pow(abs(sky_y), sky_power) * advEnviroLightingParams.z`
7. `lit += D.rgb * css_amb`

### 2.7 Dynamic Per-Pixel Contrast Curve

World (`Uber`) and terrain (`TerrainAntiTile`) shaders apply a per-pixel gamma curve driven by `NdotL * shadow`:

- `gamma = 1.08 - 0.13 * (NdotL * shadow)`
- `lit = pow(abs(lit), gamma)`

Shadowed areas (`NdotL * shadow = 0`) use `gamma = 1.08` to deepen shadows, while directly lit areas (`NdotL * shadow = 1`) use `gamma = 0.95` to lift highlights.

### 2.8 Two-Color and Sky-Blended Distance Fog

Given clip-space distance `dist = length(clip_pos.xyz)` and view distance `view_dist = length(cameraPos - worldPos)`:

1. `fog_amt = saturate(dist * FogParams1.x) * FogParams0.x + saturate(dist * FogParams1.y - FogParams1.z) * FogParams0.y`
2. `fog_col = IsTwoColorFog ? (FogColor0.rgb + FogColorRange.rgb * saturate(dist * FogParams0.z - FogParams0.w)) : FogColor0.rgb`
3. When `IsTwoColorFog` is enabled, elevation blend `sky_t = saturate(((worldPos.y - cameraPos.y) * 1.75) / view_dist)` blends `fog_col = lerp(fog_col, FogColorSky.rgb, sky_t)` and scales `fog_amt = fog_amt * (1.0 + sky_t * (sky_fog_boost - 1.0))`, so a value of 1 changes nothing.
4. `out.rgb = saturate(lerp(lit, fog_col, fog_amt) + minReturnColor)` (default `minReturnColor = vec3(0.005882)`).
5. When `#emissive` is enabled, emissive adds after fog: `out.rgb += D.rgb * diffuseFlatColorProp.rgb * emissive_mask * saturate(1.4 - fog_amt)`. This sum happens in gamma space at a scale of 1. The 8-bit target stops it at 1.
6. The glow takes the place of the light. When `#emissive` is enabled, the lit colour is multiplied by `1 - emissive_mask` before the contrast curve of the base pass. This holds for a white `diffuseFlatColorProp`.

### 2.9 Alpha-Channel Bloom Output

The forward render target stores the bloom mask in its alpha channel:

1. `spec_lum = dot(vec3(0.333), eff_light * G.rgb)`
2. `spec_bloom = max(0.0, spec_lum * (shadow * spec_term - bloomParams1.z) * bloomParams1.w)`
3. `out.a = alphaAsBloomAmount.y * min(opacity, DiffuseTextureAlphaMax) + (spec_bloom + bloomParams.x * emissive_bloom) * alphaAsBloomAmount.x`
4. In `Uber`, `emissive_bloom` is the emissive mask itself. The fog does not fade it. The plain diffuse brightness of a solid surface is never part of the mask.
5. `Vegetation` and `Grass` write 0 in the alpha channel, so those plants do not bloom. `VegetationHighQuality` writes the bloom of its highlight, and its glow mask when `#emissive` is enabled.
6. A blended surface blends the alpha channel with the same factors as the colour.

## 3. Additive Per-Light Pass (`Uber` Local Lights)

Point, spot, and projected lights execute as additive forward passes over affected geometry:

1. Sample `lightIlluminationMap` (projected cone/gobo) and `lightFalloffMap` at `(radial_dist, 0.5)`.
2. `atten = illum.rgb * falloff.rgb`; discard fragment if `dot(vec3(1.0), atten) < 0.0078125`.
3. Sample `rampLightMap` at `(NdotL * 0.484375 + 0.5, shadow * ao * 0.5 + 0.25)` and multiply by the line below. With ambient occlusion, `ao_light` is `(saturate(shadow - 0.15) * (1 - ao) + ao) * (1 + 0.05 * ao)`. Without it, `ao` is 1 and `ao_light` is 1.05:
   `ramp_col * ao_light * (0.5 + shadow * 0.15 * saturate(NdotL) + saturate(saturate(-0.25 - NdotL) + shadow) * 0.45) * diffuseLightColor.rgb * atten`.
4. Evaluate the same Phong specular (`G.a * 63.0 + 1.0`), stylized rim (with fixed multiplier `1.5`), contrast curve `pow(abs(lit), 1.08 - 0.13 * NdotL * shadow)`, and fog.

## 4. Character Shader Equations

### 4.1 Skin (`SkinB`)

- **Normal composition:** Combines base normal map, age normal map (`ageMap`), and 4-channel masked expression wrinkles (`animatedWrinkleMap` + `animatedWrinkleMask` weighted by `animatedWrinkleMult1` and `animatedWrinkleMult2`).
- **Dual-ramp RGB subsurface scattering:** Samples `rampLightMap` three times:
  1. Red channel using a softened/wrapped `NdotL` (simulating red subsurface scatter across the terminator).
  2. Green and blue channels using the unsoftened `NdotL`.
  3. Ambient wrap ramp at `v = 0.25`, blended by skin scatter weight.
- **Shadow lift:** Adds `saturate(0.35 - NdotL) * 0.1125` to `eff_light`.
- **Complexion and facepaint:** `skin_albedo = lerp(base_albedo * (flush_mod * complexion.rgb), facepaint.rgb, facepaint.a)`.
- **Specular and flesh sheen:** Specular is scaled by `0.625` with exponent `G.a * 64.0 + 1.0`. Adds `base_albedo * flushTone * saturate((NdotV - 0.27) * 3.0) * fleshBrightness` before multiplying by `eff_light`.
- **No per-pixel contrast gamma:** Unlike `Uber`, `SkinB`, `HairC`, `Eye`, and `Garment` do not apply the `1.08 - 0.13 * NdotL * shadow` power curve.

### 4.2 Hair (`HairC`)

- **Palette math:** Evaluates `HuePixel` from `_h` palette map (`H = g * 0.3923 - 0.09806 + pal.x`, `S = (b * 0.5882)^pal.y * (1 - pal.y)`, `L = lerp(pal.z, 1.0, pal.w * (a * 0.70588)^pal.w)`), then multiplies lightness by `saturate(lerp(r, 1.0, r * pal.z))` (not raw `r`).
- **Anisotropic highlight:** Samples `directionMap` at `(saturate(NdotL), dot(N, V))` and blends the anisotropic highlight with Phong specular (`G.a * 64.0 + 1.0`) tinted by normalized `(albedo + 0.05)`.

### 4.3 Eyes (`Eye`)

- **Ambient floor lift:** Adds `+0.3` to diffuse light and `+0.2` to specular light so eyes remain legible in dark interiors.
- **Dual specular highlights:**
  1. Iris inner highlight: `pow(saturate(dot(reflect(-L, N_iris), V)), 9.0) * (albedo * gloss * 1.2 * (iris_mask * 2.5 + 0.5))`.
  2. Cornea wet glint: `pow(saturate(dot(reflect(-L_cornea, N_cornea), V)), 25.0) * (iris_mask * 1.1)`, where `L_cornea = normalize(V * 0.6 + L * vec3(0.4, 0.2, 0.4))`.

### 4.4 Garments and Armor (`Garment`)

- Evaluates `HuePixel` palette and metallic/non-metallic specular tinting from `palette1Specular` and `palette1MetallicSpecular`.
- Computes a Blinn-Phong satin/metallic sheen term `pow(abs(dot(N, normalize(L + V))), 7.0)` blended into key/ambient lighting alongside standard Phong specular (`G.a * 64.0 + 1.0`).

## 5. Environment Shaders (`Water`, `Skydome`, `Glass`, `Ice`)

- **Water (`Water`):** Samples a domain-warped base normal map (`n * 0.2` UV warp) into two counter-scrolling normal map layers, sums `(n1.xy + n2.xy - 1.0) * normal_scale`, perspective-stabilizes by `V.y * V.y + 0.1`, evaluates Fresnel `(1.0 - min(max(dot(N, V), 0.0), 0.4))^4 + (1.0 - N.y) * 10.0`, blends `waterShallowColor` to deep water color, and combines ramp lighting with reflection and sun specular.
- **Skydome (`Skydome`):** Outputs the unlit skydome diffuse color unchanged. The alpha output is the bloom mask, `saturate(dot(rgb, vec3(0.33333)) - bloom_threshold) * bloom_scale`. The color itself is never brightened.
- **Glass (`Glass`):** Combines ramp lighting, Phong specular (`gloss.a * 63 + 1`), hemisphere sky reflection, Fresnel grazing reflection, and dynamic glass alpha `min(saturate(opacity * glass_scale + saturate(spec) + dot(refl, vec3(0.3, 0.6, 0.1))), 1.0)`.
- **Ice (`Ice`):** Samples the diffuse texture at mip LOD `3.0` with tangent-space parallax offset `(-V_ts.xy / abs(V_ts.z + 2.0)) * 25.0 * saturate(V_ts.z * 2.0) * 0.00195312`, then evaluates ramp lighting, Phong specular (`gloss.a * 63 + 1`), stylized rim, and hemisphere sky reflection without the contrast gamma curve.

## 6. Post-Processing Pipeline

1. **Bloom Blur (`BloomBlurPass`):** 7-tap weighted separable blur over the scene's bloom buffer using `filterTaps[0..6].z`.
2. **Bloom Composite (`BloomComposite`):** Combines the main scene (`glossMap`) with three bloom mip tiers:
   - Tier 1 (4-tap box average, weight `bloomParams.y`, default `0.4`).
   - Tier 2 (7-tap kernel `[0.15, 0.30, 0.15, 0.10, 0.10, 0.10, 0.10]`, weight `bloomParams.z`, default `0.7`).
   - Tier 3 (12-tap wide Gaussian `[0.035714, 0.035714, 0.107142, 0.178574, 0.107142, 0.035714, ...]`, weight `bloomParams.w`, default `1.0`).
   - `final = scene + bloomParams.y * tier1 + bloomParams.z * tier2 + bloomParams.w * tier3`.
3. **Color Grading (`ColorLUTRemap`):** Samples a 32x32x32 3D LUT at `rgb * 0.96875 + 0.015625` (`(31/32) * rgb + (0.5/32)`), optionally preceded by FXAA using luma weights `(0.299, 0.587, 0.114)`.

## 6. Gap Comparison Against Current OpenHero Shaders

| Stage | SWTOR Exact Math | Current OpenHero Implementation | Gap |
| --- | --- | --- | --- |
| World (`Uber`) | Ramp-mapped lighting + Phong (`gloss.a * 63 + 1`) + rim + sky reflection + `pow(1.08 - 0.13 * NdotL * shadow)` | `uber.wgsl` and `swtor_lighting.wgsl` use the same ramp, Phong, rim, sky reflection and contrast curve, then the environment reflection and fog. | Minor: the rim is 0.65 times and the sky reflection 0.45 times the room's value, and both are capped at 2. |
| Local Lights | Additive forward pass with `lightIlluminationMap`, `lightFalloffMap`, and `rampLightMap` | `swtor_char_lighting.wgsl` samples the illumination, falloff and ramp textures for each lamp. A light grid picks the lamps that reach a pixel, and one forward pass adds them all. | Minor: one pass instead of one pass for each light. `SWTOR-LIGHTING-PARITY-GAPS.md` lists what remains. |
| Skin (`SkinB`) | 3-tap RGB-split ramp SSS + `flushTone` + `fleshBrightness` + age/wrinkle normals | `skin.wgsl` uses the 3-tap split ramp, `flushTone`, `fleshBrightness`, and the age and wrinkle normals. | No known gap in this math. |
| Hair (`HairC`) | `directionMap` anisotropic LUT + `HuePixel` occlusion `lerp(r, 1, r * bri)` | `hair.wgsl` samples the `directionMap` lookup texture. `hair.wgsl` and `palette.rs` both use the `HuePixel` occlusion formula. | Minor: the palette map is read at the size that fits the distance, not at SWTOR's half size. |
| Eyes (`Eye`) | Dual `pow(9)` iris + `pow(25)` cornea glint + `+0.3/+0.2` lift | `eye.wgsl` uses `pow(9)` for the iris, `pow(25)` for the cornea and the `+0.3/+0.2` lift. | No known gap in this math. |
| Garment (`Garment`) | `pow(|N·H|, 7)` sheen + Phong (`gloss.a * 64 + 1`) + ramp | `garment.wgsl` uses the `pow(7)` sheens, Phong (`gloss.a * 64 + 1`) and the ramp. | No known gap in this math. |
| Terrain (`Uber`, and `TerrainAntiTile` for a few Tython materials) | Same `Uber` ramp + Phong + rim + sky reflection + contrast curve + distant anti-tile | `terrain_splat.wgsl` and `terrain_hms.wgsl` call `swtor_terrain_lighting.wgsl`, which has the ramp, Phong, rim, sky reflection and contrast curve. | Minor: the layers are mixed first and lit once, and the detail fades out from 85 m to 100 m. |
| Bloom | Alpha-channel bloom mask + 3-tier composite (`bloom_intensity` times `0.2 / 0.6 / 0.7`), added in gamma space | `swtor_bloom.wgsl` takes the whole masked colour in gamma space, uses the same tier weights and adds the bloom in gamma space. It also adds a share of any colour above 1 from effects. See-through effects hold their bloom in their own colour. | Minor: the blur is simpler. `SWTOR-LIGHTING-PARITY-GAPS.md` lists what remains. |
| 3D Color LUT | 32x32x32 3D LUT at `rgb * 0.96875 + 0.015625` | `colorcube.wgsl` at `(dims - 1)/dims * srgb + 0.5/dims` | **Exact match** (for 32x32x32 LUTs). |
