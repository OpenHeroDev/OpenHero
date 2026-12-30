---
schema_version: 1
document_type: shadow_render_optimization_audit
repository: /run/media/system/HD2/working files/OpenHero
branch: main
commit: b2a4cfd
audit_date: "2026-12-15"
total_3d_material_pipelines: 28
total_ui_material_pipelines: 1
total_wgsl_shaders: 35
---

# OpenHero Shadow and Render Performance Audit

This document records a full vertical audit of OpenHero's shadow and rendering pipeline at commit `b2a4cfd` (`0.3.2`). It covers shadow configuration and culling, all 28 3D material pipelines and 1 UI material pipeline, all 35 WGSL shaders, post-processing passes, scene geometry and batching, character skinning and combat FX, secondary cameras and HUD transport, texture compression, and per-frame GPU upload churn. It also documents seven low-cost or net-faster graphical improvements.

## Priority Summary

| ID | Category | Severity | Primary Location | Expected Impact |
| :--- | :--- | :--- | :--- | :--- |
| `SR-01` | Shadows | High | `crates/viewer/src/swtor_lighting.wgsl`, `swtor_char_lighting.wgsl`, `glass.wgsl` | Eliminates 40% to 50% of shadow texture fetches via backface early-out |
| `SR-02` | Shadows | High | `crates/viewer/src/swtor_lighting.wgsl`, `swtor_char_lighting.wgsl` | Cuts mid and far cascade shadow bandwidth by 50% to 80% |
| `SR-03` | Shadows | High | `crates/openhero/src/scene_setup.rs` | Cuts spot shadow rasterization by 4x on Low and Medium presets |
| `SR-04` | Shadows | High | `crates/viewer_lighting/src/lib.rs` | Eliminates 3 to 4 full directional shadow passes in deep interiors |
| `SR-05` | Shadows | Medium-High | `crates/openhero/src/area_stream.rs`, `viewer/src/*.rs`, `viewer_bodies/src/lib.rs` | Removes wasted shadow casters for transparent, tiny, and distant geometry |
| `SR-06` | Shadows | Low-Medium | `crates/viewer/src/swtor_lighting.wgsl` | Skips shadow sampling on 100% fogged pixels |
| `SR-07` | Shaders | Critical | `crates/viewer/src/swtor_char_lighting.wgsl`, `viewer_lighting/src/lib.rs` | Eliminates up to 1,024-iteration linear light loop per character pixel |
| `SR-08` | Post-Process | High | `crates/viewer/src/swtor_bloom.wgsl`, `swtor_bloom.rs`, `colorcube.rs` | Cuts bloom composite from 24 to 4 full-res taps and removes 1 fullscreen pass |
| `SR-09` | Shaders | High | World and character `.wgsl` files, `atlas_char_prepass.wgsl` | Restores hardware Early-Z and Hi-Z rejection on opaque geometry |
| `SR-10` | Post-Process | High | `crates/openhero/src/hover_glow.rs`, `hover_glow.wgsl` | Eliminates frame drop when hovering NPCs or corpses |
| `SR-11` | Post-Process | Medium | `crates/viewer/src/force_ghost.rs`, `force_ghost_post.wgsl` | Cuts Force Ghost blur cost by 4x to 16x and removes 32 `exp()` calls per pixel |
| `SR-12` | Shaders | Medium | `crates/viewer/src/terrain_splat.wgsl`, `terrain_hms.wgsl` | Fixes non-uniform `textureSample` seams and cuts terrain fragment bandwidth |
| `SR-13` | Shaders | Medium | `swtor_lighting.wgsl`, `swtor_char_lighting.wgsl`, `uber.rs`, VFX shaders | Removes redundant `pbr_input`, duplicate `pow()`/`textureLoad()`, and 8 dead bindings |
| `SR-14` | Pipelines | High | All 27 custom `MaterialPlugin` registrations | Stops compiling and dispatching prepass/shadow phases for non-opaque/FX materials |
| `SR-15` | Geometry | High | `crates/openhero/src/area_stream.rs`, `viewer/src/lib.rs` | Reduces up to 10,000 visible prop submissions via distance culling and merging |
| `SR-16` | Geometry | High | `crates/openhero/src/grass.rs` | Removes per-frame `HashMap` rebuild, adds LOD, and switches to `U16` indices |
| `SR-17` | Geometry | Medium | `crates/viewer/src/terrain.rs`, `crates/openhero/src/area_stream.rs` | Halves terrain index bandwidth and uses intermediate `.hms` LODs |
| `SR-18` | Materials | Medium | `water.rs`, `hologram.rs`, `force_ghost.rs`, `area_stream.rs`, `atlas_char.rs` | Fixes material leaks across area loads and shared dissolve mutation |
| `SR-19` | Characters | High | `crates/viewer_bodies/src/lib.rs` | Skips off-screen and distant NPC posing, joint writes, and cloth physics |
| `SR-20` | Render Graph | High | `crates/openhero/src/scene_setup.rs` | Avoids doubling opaque geometry submission when soft particles are absent |
| `SR-21` | HUD | Medium-High | `crates/openhero/src/flash/render.rs`, `crates/flash_hud/src/gpu_blit.rs` | Removes 6 ms main-thread nameplate stall and full-screen GPU copy |
| `SR-22` | Combat FX | Medium | `fx/particle_sim.rs`, `fx/step.rs`, `blaster.rs` | Eliminates per-frame `get_mut` dirtying, model particle cloning, and bolt mesh allocs |
| `SR-23` | GPU Upload | High | `crates/viewer_lighting/src/lib.rs` | Stops unconditional 147 KB/frame storage buffer re-upload |
| `SR-24` | Render Thread | High | `crates/viewer/src/swtor_bloom.rs`, `force_ghost.rs` | Stops creating 8 bloom (and 3 Force Ghost) GPU buffers and bind groups per frame |
| `SR-25` | GPU Upload | Medium-High | `crates/openhero/src/area_stream.rs`, `crates/viewer/src/water.rs` | Deletes dead `animate_water` and moves water scroll to WGSL |
| `SR-26` | ECS Churn | Medium | `force_ghost.rs`, `hologram.rs`, `viewer_lighting/src/lib.rs`, `scene_setup.rs`, `hover_glow.rs` | Stops unconditional per-frame component inserts, transform writes, and clones |
| `SR-27` | VRAM | High | `crates/viewer/src/materials.rs`, `dds.rs`, `terrain_splat.rs` | Cuts normal map VRAM by 4x via BC5 and removes duplicate gloss/roughness uploads |
| `SR-28` | RAM | Medium | `crates/viewer/src/materials.rs`, `area_stream.rs`, `model.rs`, `swtor_lights.rs` | Stops retaining duplicate CPU copies of textures and rigid meshes |
| `SR-29` | Telemetry | Low-Medium | `crates/openhero/src/perf.rs` | Fixes `log_draw_stats` under-reporting across `ExtendedMaterial` types |

---

## Shadow Pipeline Bottlenecks

### SR-01 Missing Backface Early-Out Before Shadow Sampling

World, terrain, vegetation, glass, and character shaders fetch directional and local shadows without testing whether the surface faces the light.

- **World and terrain shaders** in [swtor_lighting.wgsl](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/swtor_lighting.wgsl#L559-L562) (`apply_swtor_uber_lighting`) call `swtor_fetch_directional_shadow` unconditionally whenever `MESH_FLAGS_SHADOW_RECEIVER_BIT` and directional shadows are enabled. Back-facing pixels where `dot(N, L) <= -0.1` compute `term == 0.0` and discard the 7 to 14 hardware PCF taps afterward.
- **Vegetation shaders** in [swtor_lighting.wgsl](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/swtor_lighting.wgsl#L630-L635) (`apply_swtor_vegetation_lighting`) compute `term` on line 630 but do not gate `swtor_fetch_directional_shadow` on `term > 0.0`.
- **Glass and character shaders** in [glass.wgsl](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/glass.wgsl#L96-L99), `atlas_char.wgsl`, `skin.wgsl`, `garment.wgsl`, `garment_scrolling.wgsl`, `hair.wgsl`, `eye.wgsl`, `creature.wgsl`, and `uber_hueable.wgsl` also call directional shadow sampling without a `term > 0.0` guard.
- **Local light shadows** in [swtor_lighting.wgsl](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/swtor_lighting.wgsl#L246-L302) and [swtor_char_lighting.wgsl](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/swtor_char_lighting.wgsl#L1064-L1068) sample point and spot shadows before checking `dot(N, L) > -0.1`. Character local shadows also scan Bevy's clustered light list inside `swtor_fetch_local_shadow` even when `swtor_local_min_shadow(light)` is already `1.0`.
- **Target fix.** Gate directional shadow fetches on `term > 0.0` (and `geom_ndotl > -0.4`, matching the unused helper at [swtor_char_lighting.wgsl](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/swtor_char_lighting.wgsl#L1675-L1676)), and gate local shadow fetches on `dot(N, L) > -0.1` and `min_shadow < 0.999`.

### SR-02 Full 7-Tap and 14-Tap PCF on Distant Cascades and Low Quality

Both `swtor_sample_cascade_pcf7` in [swtor_lighting.wgsl](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/swtor_lighting.wgsl#L364-L404) and its counterpart in [swtor_char_lighting.wgsl](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/swtor_char_lighting.wgsl#L515-L571) execute 7 hardware PCF taps (28 depth comparisons) on every cascade out to 140–260 meters. Inside the 10% cascade overlap band (`overlap_proportion: 0.1`), `swtor_fetch_directional_shadow` executes `swtor_sample_cascade_pcf7` twice for 14 hardware PCF taps (56 depth comparisons) per pixel, regardless of the Shadow Quality preset.

- **Target fix.** Run the multi-tap PCF kernel only on cascade 0 (and optionally cascade 1 on Medium and High), use 1-tap hardware 2x2 PCF on cascades 2 and 3, and skip dual-cascade overlap blending on far cascades and on Low quality.

### SR-03 Unconfigured Spot Light Shadow Map Resolution

OpenHero initializes `DirectionalLightShadowMap` in [main.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/main.rs#L375-L377) (`1024` for Low and Medium, `2048` for High) and syncs it in `sync_shadow_settings` in [scene_setup.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/scene_setup.rs#L153-L190), but never inserts `PointLightShadowMap`. In Bevy 0.19, `PointLightShadowMap` defaults to `1024` and governs `SpotLight` shadow map resolution as well, forcing every active shadow-casting spot lamp to render a `1024x1024` shadow map even on Low quality.

- **Target fix.** Insert `PointLightShadowMap` at startup and sync it in `sync_shadow_settings` (`512` on Low and Medium, `1024` on High).

### SR-04 Unbounded Outdoor Reach BFS Keeping Sun Shadows Active Indoors

In [viewer_lighting/src/lib.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer_lighting/src/lib.rs#L1300-L1335), `can_reach_outdoor_room` runs an unbounded breadth-first search across the entire area's portal graph. Any indoor room transitively reachable from an outdoor room keeps directional sun shadows enabled even deep inside caves or multi-room buildings, forcing Bevy to render all 3 or 4 directional cascades every frame.

- **Target fix.** Bound `can_reach_outdoor_room` to 1 or 2 portal hops to match the 2-hop portal reach used by `shadow_near_lamps`.

### SR-05 Shadow-Casting Gaps on Transparent, Tiny, and Distant Geometry

Several entity classes still cast shadows into directional cascades unnecessarily.

- `GlassMaterial` ([glass.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/glass.rs#L107-L126)), `HologramMaterial` ([hologram.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/hologram.rs#L525-L549)), and non-`SkyPart` `SkydomeMesh` ([skydome.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/skydome.rs#L92-L112)) do not insert `NotShadowCaster`.
- `DestroyablePart`, `PathMover`, `DynamicPlaceableVisual`, and unmanaged props in [area_stream.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/area_stream.rs#L3328-L3421) bypass the `< 2.5 m` diagonal `NotShadowCaster` check.
- Character submeshes in [viewer_bodies/src/lib.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer_bodies/src/lib.rs#L1910-L1920) cast shadows for every piece, including `EyeMesh` eyeballs and distant NPCs.
- Alpha-tested SpeedTree props (`VegetationMaterial`) with diagonals of at least 2.5 meters cast alpha-masked shadows into all 4 cascades, disabling Early-Z in shadow passes.
- Out-of-frame props in [area_stream.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/area_stream.rs#L4985-L4988) remain `Visibility::Inherited` out to `draw_distance` (200 m) and 450–500 m for large props, so they still submit into shadow views when far past `shadow_distance`.

- **Target fix.** Add `NotShadowCaster` to glass, holograms, non-skyscene skydomes, `EyeMesh`, and small dynamic props, and add a foliage shadow toggle or distance cutoff for SpeedTrees and distant NPCs.

### SR-06 Shadow Sampling on Fully Fogged Fragments

In [swtor_lighting.wgsl](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/swtor_lighting.wgsl#L559-L588), directional and local shadows are sampled before `swtor_apply_fog` runs. Fragments at 100% distance fog opacity still pay the full directional and local shadow cost.

- **Target fix.** Compute fog opacity early when `fog_max >= 0.999` and skip shadow fetches when fog opacity reaches `1.0`.

---

## Shader, Lighting, and Post-Processing Bottlenecks

### SR-07 Unclustered Per-Fragment Local Light Loop in Character Shaders

World shaders evaluate local lights through Bevy's clustered forward grid (`ClusterConfig::FixedZ { total: 4096, z_slices: 24 }`), whereas all eight character shaders loop linearly over every active light in `swtor_local_lights` (up to `MAX_LOCAL_LIGHTS = 1024`) in [swtor_char_lighting.wgsl](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/swtor_char_lighting.wgsl#L915-L1070).

- `sync_swtor_local_lights` in [viewer_lighting/src/lib.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer_lighting/src/lib.rs#L1804-L1866) uploads lights even when `SWTOR_LIGHT_FLAG_DO_CHARACTERS` is zero, despite character shaders being the sole consumer of this buffer.
- `swtor_sample_local_light` computes `sqrt(max(dist_sq, 1e-6))` and divides `to_light / dist` before checking bounding-sphere range or oriented box bounds.
- When a light casts shadows, `swtor_fetch_local_shadow` ([swtor_char_lighting.wgsl](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/swtor_char_lighting.wgsl#L845-L911)) runs a nested loop over Bevy's clustered lights to match the shadow map index by position.
- **Target fix.** Filter `sync_swtor_local_lights` by `SWTOR_LIGHT_FLAG_DO_CHARACTERS` and camera reach, add an early `dist_sq > range_sq` check before `sqrt`, and migrate character local lights onto Bevy's clustered grid or a per-character top-K index list.

### SR-08 Twenty-Four Full-Resolution Texture Samples in Bloom Composite

`fs_composite` in [swtor_bloom.wgsl](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/swtor_bloom.wgsl#L74-L116) executes 24 texture samples per full-resolution pixel (1 scene, 4 tier-1, 7 tier-2, and 12 tier-3 samples), even though tiers 1 through 3 were already blurred across 6 separable passes. `ColorCubePlugin` ([colorcube.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/colorcube.rs)) then runs a second full-resolution `ViewTarget` pass immediately afterward.

- **Target fix.** Reduce `fs_composite` to 4 samples per full-resolution pixel (1 scene plus 1 bilinear tap per blurred tier) and merge `ColorCube` into the bloom composite pass to eliminate one full-resolution `ViewTarget` ping-pong.

### SR-09 Unconditional Discard in Opaque Shaders Breaking Early-Z and Hi-Z

World surface shaders (`uber.wgsl`, `terrain_hms.wgsl`, `terrain_splat.wgsl`, `ice.wgsl`, `skydome.wgsl`) invoke `alpha_discard` without `#ifdef MAY_DISCARD`. All eight character shaders plus [atlas_char_prepass.wgsl](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/atlas_char_prepass.wgsl#L33) also compile `swtor_player_dissolve_should_discard` + `discard` unconditionally, even though `dissolve_factor == 0.0` for over 99% of character draw calls.

- **Target fix.** Guard `alpha_discard` with `#ifdef MAY_DISCARD` and move player dissolve behind a `PLAYER_DISSOLVE` shader def enabled only while `dissolve_factor > 0.001`.

### SR-10 Full-Resolution Hover Glow Silhouette and Fullscreen Outline Loop

When hovering any NPC or corpse, [hover_glow.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/hover_glow.rs#L100-L247) re-renders the hovered character at full window resolution using its full character lighting shader (including the 1024-light loop). [hover_glow.wgsl](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/hover_glow.wgsl#L10-L22) then runs 25 texture samples, 12 `sin()` calls, and 12 `cos()` calls across 100% of the screen.

- **Target fix.** Render `GlowCamera` at half resolution with a minimal unlit mask material, replace the 24 trig calls with a constant offset array, and bound the UI quad to the hovered entity's screen-space rectangle.

### SR-11 Full-Resolution Force Ghost Separable Gaussian Blur

When a Force Ghost is visible, [force_ghost_post.wgsl](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/force_ghost_post.wgsl) runs horizontal and vertical 33-tap separable Gaussian blurs on full-resolution `Rgba16Float` targets, executing 66 samples and 32 `exp()` calls per full-resolution pixel.

- **Target fix.** Downsample the Force Ghost mask to half or quarter resolution before blurring, and precompute the Gaussian kernel weights on the CPU.

### SR-12 Terrain Splat Bandwidth and Non-Uniform Texture Sampling

[terrain_splat.wgsl](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/terrain_splat.wgsl#L52-L86) fetches up to 4 weight textures and 16 layer textures per fragment, calls `textureSample` inside a non-uniform `if (weight <= 0.001) continue` branch, and executes splatting before `#ifdef PREPASS_PIPELINE`. [terrain_hms.wgsl](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/terrain_hms.wgsl#L70-L89) also executes `macro_blend` (4 trig operations) before `#ifdef PREPASS_PIPELINE`.

- **Target fix.** Hoist `dpdx(world_xz)` and `dpdy(world_xz)` into `textureSampleGrad`, move terrain shading inside the `#else` branch of `#ifdef PREPASS_PIPELINE`, and cap active blended layers per pixel.

### SR-13 Redundant PBR Input Calls, Repeated ALU Math, and Unused Uber Bindings

- **Unused or double-sampled `pbr_input_from_standard_material`:** [post_accum_blend.wgsl](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer_bodies/src/post_accum_blend.wgsl#L28) runs `pbr_input_from_standard_material` and discards the result before checking `accum_ext.enabled == 0u`, and uses 5 `pow()` calls instead of a running decay multiply. [water.wgsl](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/water.wgsl#L56-L82), [hologram.wgsl](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/hologram.wgsl#L65-L82), [ice.wgsl](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/ice.wgsl#L63-L93), [soft_particle.wgsl](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer_bodies/src/soft_particle.wgsl#L77-L88), [atlas_char.wgsl](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/atlas_char.wgsl#L144-L245), [skydome.wgsl](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/skydome.wgsl#L39), and [opacity_fade.wgsl](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/opacity_fade.wgsl#L24) also pay for texture reads inside `pbr_input_from_standard_material` that are overwritten or ignored.
- **Disabled layers still sampled:** [animated_uv.wgsl](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/animated_uv.wgsl#L142-L143) samples `layer1` and `layer2` even when disabled.
- **Repeated lighting ALU and uniform loads:** [swtor_lighting.wgsl](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/swtor_lighting.wgsl#L43-L591) performs 7 `textureLoad` calls per fragment from `ramp_tex` row 3, evaluates `swtor_linear_to_srgb(base_color.rgb)` twice, and evaluates both arms of `select()` for `key_col`. [swtor_char_lighting.wgsl](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/swtor_char_lighting.wgsl#L29-L37) calls `swtor_preview_view()` 4 to 6 times per fragment, computes `swtor_extract_gloss` before overwriting it with `gloss_map_texture` in 7 character shaders, and performs two 4x4 matrix multiplies in `swtor_clip_fog_distance` ([swtor_char_lighting.wgsl](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/swtor_char_lighting.wgsl#L1543-L1548)).
- **Dead bindings:** `UberMaterialExt` in [uber.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/uber.rs#L850-L865) binds `@binding(103)` (`gloss_map_texture`) and `@binding(120..127)` (`lighting_buffer`, cloud textures, `local_lights_buffer`, `gobo_atlas_texture`, `falloff_ramp_texture`), none of which `uber.wgsl` references.

---

## Scene Geometry, Draw Calls, Material Pipelines, and Culling

### SR-14 Unnecessary Prepass and Shadow Pipelines on Custom Material Plugins

All 27 custom 3D `MaterialPlugin` registrations (`22` in `crates/viewer/src/` and `5` in [viewer_bodies/src/lib.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer_bodies/src/lib.rs#L53-L57)) use `::default()`, leaving `prepass_enabled: true` and `shadows_enabled: true`. Because `MainCamera` enables `DepthPrepass`, Bevy compiles and dispatches prepass and shadow pipeline infrastructure for 16 materials that never write opaque depth or cast shadows: `WaterMaterial`, `SkydomeMaterial`, `GlassMaterial`, `OpacityFadeMaterial`, `HologramMaterial`, `ForceGhostMaterial`, `HmsTerrainMaterial`, `TerrainSplatMaterial`, `AnimatedUvMaterial`, `AnimatedVfxMaterial`, `AnimatedFlipbookMaterial`, `SoftParticleMaterial`, `ProjectorDecalMaterial`, `BlasterBoltMaterial`, `PostAccumBlendMaterial`, and `DistortionMaterial`.

- **Target fix.** Set `prepass_enabled: false` and `shadows_enabled: false` on plugins that do not cast shadows or write opaque depth.

### SR-15 High Static Prop Submission Count Without Distance Culling or Merging

Software occlusion (`OPENHERO_OCCLUSION`) is disabled by default ([viewer/src/lib.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/lib.rs#L246-L258)), static props spawn 1 entity per submesh with no chunk merging, and props without authored LODs have no `VisibilityRange`. Up to `10,000` props can be visible out to `200 m`, submitting each into `DepthPrepass`, up to 4 directional shadow cascades, and the main pass.

- **Target fix.** Add bounding-diagonal `VisibilityRange` tiers for small clutter (for example, culling diagonals under `1.5 m` at `50 m` to `60 m`) and merge static clutter sharing `(Material, RoomLighting)` within 80 m chunks.

### SR-16 Grass Overdraw, Missing LOD, U32 Indices, and Per-Frame HashMap Rebuild

[grass.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/grass.rs#L184-L351) batches grass into 32 m chunks with 3 crossed double-sided alpha-tested cards per blade out to `83 m` (`113 m` unload), producing 60 to 320 draw calls with no LOD and participating in `DepthPrepass`. In addition, `grass::stream` ([grass.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/grass.rs#L220)) allocates a fresh `HashMap<ChunkKey, Vec2>` every frame, `blade_mesh` ([grass.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/grass.rs#L351)) emits `Indices::U32` instead of `U16`, and spawned chunks omit precomputed `(Aabb, NoAutoAabb)`.

- **Target fix.** Reuse a persistent `HashMap` or iterate `Vec` directly, switch `blade_mesh` to `Indices::U16` when vertex count is at most `65,535`, attach worker-computed `(Aabb, NoAutoAabb)`, and add a distance fade or 1-card distant LOD.

### SR-17 Terrain U32 Indices, Missing Intermediate LODs, and Unbatched Splat Tiles

`terrain_bevy_mesh` in [terrain.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/terrain.rs#L10-L18) emits `Indices::U32` for 4,096-vertex tiles where `Indices::U16` halves index bandwidth. `update_terrain_lod` in [area_stream.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/area_stream.rs#L5144-L5193) builds only 2 LODs, jumping directly from 7,938-triangle LOD 0 to the coarsest `.hms` LOD at `100 m`, and each painted tile uses a unique `TerrainSplatMaterial` with zero cross-tile batching.

- **Target fix.** Switch `terrain_bevy_mesh` to `Indices::U16`, enable intermediate `.hms` LODs, and batch or simplify distant tiles beyond `200 m`.

### SR-18 Material Caching Gaps, Cross-Area Leaks, and Shared Dissolve Mutation

- `water.rs` ([water.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/water.rs#L102)) allocates a new `WaterMaterial` per water body without caching or `ForgetMaterials` cleanup.
- `hologram.rs` ([hologram.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/hologram.rs#L248-L255)) and `force_ghost.rs` ([force_ghost.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/force_ghost.rs#L176-L195)) only prune `StandardMaterial` entries on area unload, leaking entries keyed by upgraded character materials.
- Skybox parts with `fog_enabled || !unlit` in [area_stream.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/area_stream.rs#L3262-L3273) clone and allocate a new `StandardMaterial` per entity instead of caching.
- `sync_character_dissolve` in [atlas_char.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/atlas_char.rs#L249-L319) mutates `dissolve_factor` directly on a shared cached material handle rather than cloning on write.
- Six character/prop plugins (`eye.rs`, `garment.rs`, `garment_scrolling.rs`, `creature.rs`, `uber_hueable.rs`, `atlas_char.rs`) bypass their caches whenever `no_self_shadow || shadow_id != 0`.

---

## Character Skinning, FX, Secondary Cameras, and HUD Rendering

### SR-19 Missing Frustum Culling and Rate Throttling for NPC Animation and Cloth

`animate_skinned_bodies` in [viewer_bodies/src/lib.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer_bodies/src/lib.rs#L5860-L6811) only distance-culls non-combat NPCs (`sim.is_none()`) beyond `80.0 m` from the player. It does not check `ViewVisibility`, never culls `sim.is_some()` NPCs at any distance, and writes all 60 to 110+ joint `Transform` components, `DynamicSkinnedMeshBounds` CPU AABBs, and cloth physics every frame at full frame rate for off-screen NPCs. In addition, `bind_skins` ([viewer_bodies/src/lib.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer_bodies/src/lib.rs#L5079-L5099)) bypasses the `SkinnedMeshInverseBindposes` cache for any NPC wearing cloth.

- **Target fix.** Gate pose evaluation, joint `Transform` writes, and cloth stepping on `ViewVisibility` (while keeping simulation timers/events ticking), step distant NPCs at 30 Hz or 15 Hz, and cache inverse bindposes for identical `(body_set, cloth_pieces)`.

### SR-20 Unconditional Depth Prepass on the Main Camera

[scene_setup.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/scene_setup.rs#L41) unconditionally inserts `DepthPrepass` on `MainCamera` solely for `SoftParticleMaterial` and `DistortionMaterial`, doubling opaque geometry submission on CPU-bound frames even when zero soft particles or distortion emitters are active. `soft_particle.wgsl` already provides a `#ifdef DEPTH_PREPASS` fallback.

- **Target fix.** Make `DepthPrepass` configurable or toggle it dynamically based on active soft-particle/distortion emitters, unless another effect needs it. The `GFX-03` contact shadows that used it were removed on 2026-12-29.

### SR-21 Blocking Main-Thread Wait and GPU Copy for Nameplates

While the main Flash HUD uses the zero-readback shared-GPU `blit_into` path, `show_nameplates` in [flash/render.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/flash/render.rs#L444-L465) blocks Bevy's main thread for up to `6 ms` per frame in `wait_nameplates_gpu_frame`, and nameplates still perform a full-window `copy_texture_to_texture` ([flash/render.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/flash/render.rs#L227-L238)). In addition, `GpuBlitter::draw` in [gpu_blit.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/flash_hud/src/gpu_blit.rs#L247-L288) recreates a `TextureView`, `BindGroup`, and `CommandEncoder` on every blit.

- **Target fix.** Replace the blocking wait with a non-blocking `try_take`, draw nameplates directly into the target image like the main HUD, and cache `BindGroup`s in `GpuBlitter`.

### SR-22 Per-Frame FX Material Dirtying, Model Particle Cloning, and Blaster Mesh Allocation

- `step_particle_systems` in [particle_sim.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer_bodies/src/fx/particle_sim.rs#L1931-L1947) calls `soft_materials.get_mut(bm)` on every billboard emitter every frame before checking `alpha_test_reference.is_some()`, emitting `AssetEvent::Modified` every frame.
- `step_fx` in [step.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer_bodies/src/fx/step.rs#L137-L172) calls `get_mut` every frame on every non-opaque `FxTimedMesh` even when color and UV scroll have not changed.
- Model particles in [particle_sim.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer_bodies/src/fx/particle_sim.rs#L2032-L2119) spawn 1 root entity, N child mesh entities, and 1 cloned `StandardMaterial` per particle, mutating `materials.get_mut` every frame.
- `blaster.rs` ([blaster.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer_bodies/src/blaster.rs#L686-L700)) allocates a brand-new `Mesh` via `meshes.add(...)` whenever `vert_count` changes instead of updating a grow-only mesh in place.

---

## VRAM, Texture Compression, and Per-Frame GPU Upload Churn

### SR-23 Unconditional 147 KB Storage Buffer Upload in Local Light Sync

`sync_swtor_local_lights` in [viewer_lighting/src/lib.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer_lighting/src/lib.rs#L1804-L1866) writes `src.fade = fade` on every light and calls `buffers.get_mut(&local_res.buffer)` plus `buf.set_data(...)` every single frame, re-uploading 147 KB (`1024 x 144` bytes) even when no lights moved or changed.

- **Target fix.** Diff against a cached `Local` buffer and only call `set_data` and write `src.fade` when values change.

### SR-24 Per-Frame Uniform Buffer and Bind Group Allocations in Bloom and Force Ghost

`SwtorBloomPlugin` in [swtor_bloom.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/swtor_bloom.rs#L267-L517) creates 8 transient `UniformBuffer`s and 8 `BindGroup`s on the render thread every frame. `ForceGhostPlugin` in [force_ghost.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/force_ghost.rs#L1098-L1175) creates 3 transient `UniformBuffer`s and 3 `BindGroup`s per frame when active.

- **Target fix.** Replace per-frame allocations with a persistent `DynamicUniformBuffer` and cached `BindGroup`s keyed by `(TextureViewId, BufferId)`, matching `ColorCubePlugin`.

### SR-25 Dead Water Material Mutation and Per-Frame Water Uniform Churn

`animate_water` in [area_stream.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/area_stream.rs#L567-L579) calls `materials.get_mut` every frame on `StandardMaterial` handles that were already removed from entities when `upgrade_water_materials` switched them to `WaterMaterial`. Meanwhile, `animate_water_uniforms` in [water.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/water.rs#L119-L129) calls `waters.iter_mut()` every frame even when no water exists.

- **Target fix.** Delete `animate_water` and compute `nm_offsets` from `globals.time` inside `water.wgsl` so `animate_water_uniforms` can be removed.

### SR-26 Idle Per-Frame Component Insertions, Sky Transform Writes, and Ramp Clones

- [force_ghost.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/force_ghost.rs#L867) and [hologram.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/hologram.rs#L732) call `commands.entity(main_ent).insert(...)` every frame even when inactive.
- `sync_skyscene` in [viewer_lighting/src/lib.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer_lighting/src/lib.rs#L1260-L1278) writes `*vis` and `transform.translation` unconditionally on every `SkyPart` every frame.
- `sync_swtor_ramp` in [viewer_lighting/src/lib.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer_lighting/src/lib.rs#L710-L895) allocates a `HashSet`, clones `sync_state.clouds` every frame, and lacks a diff guard on `ramps.outdoor.lighting` when `any_scrolling` is true.
- `animate_materials` in [scene_setup.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/scene_setup.rs#L800-L828) mutates `StandardMaterial::uv_transform` every frame for materials already upgraded to `UberMaterial` or `AnimatedUvMaterial`.
- `hover_glow::follow` ([hover_glow.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/hover_glow.rs#L237-L248)) copies camera transforms every frame even when `GlowCamera.is_active` is false, and `studio.active` ([viewer_lighting/src/lib.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer_lighting/src/lib.rs#L1932-L1953)) and `charselect.rs` ([charselect.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/charselect.rs#L2226)) overwrite light components every frame.

### SR-27 Uncompressed Normal, Gloss, Roughness, and Terrain Splat Textures

Static world diffuse and emissive `.dds` textures use `BC1`/`BC3` GPU compression, but large categories remain uncompressed `Rgba8` with CPU mip generation.

- **Normal maps** ([materials.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/materials.rs#L762-L813), [dds.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/dds.rs#L13-L16)) unpack DXT5nm/BC5 to `Rgba8Unorm` on the CPU instead of uploading `TextureFormat::Bc5RgUnorm` and reconstructing `z` in WGSL (4x VRAM reduction).
- **Duplicate gloss and roughness textures** ([materials.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/materials.rs#L750-L752, L1176-L1181)) upload the same `_s.dds` source twice as two separate uncompressed `Rgba8Unorm` textures (`metallic_roughness_texture` and `uber::register_gloss`).
- **Terrain splat arrays** ([terrain_splat.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/terrain_splat.rs#L100-L161)) upload uncompressed `Rgba8` `D2Array` textures (~40 MB per array) instead of `BC1`/`BC3`.

### SR-28 Duplicate CPU Memory Retention via Default RenderAssetUsages

When `self.track_upscale` is true in [materials.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/materials.rs#L1265-L1280), `Library::image_with_policy` assigns `RenderAssetUsages::default()` (`MAIN_WORLD | RENDER_WORLD`) to all character textures (normal, gloss, roughness, masks, wrinkle, emissive), even though only `base_1x` diffuse is ever read by `upscale_image_2x`. Water meshes ([area_stream.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/area_stream.rs#L628)), `terrain_image` ([area_stream.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/area_stream.rs#L728)), gobo and falloff atlases ([swtor_lights.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/swtor_lights.rs#L296-L462)), `colorcube.rs` LUTs ([colorcube.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/colorcube.rs#L103)), and rigid character/weapon `.gr2` meshes ([model.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/model.rs#L65)) also retain unused CPU copies. In addition, `model.rs` line 143 generates 16-byte `ATTRIBUTE_TANGENT` vectors even for submeshes without normal maps.

### SR-29 Incomplete Draw-Call Telemetry in Performance Logging

`log_draw_stats` in [perf.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/perf.rs#L106-L149) only queries `StandardMaterial` and `VegetationMaterial`, omitting `UberMaterial`, terrain, water, and all character `ExtendedMaterial` types. Extending this query ensures `OPENHERO_RENDER_STATS=1` reports accurate draw and batch counts while implementing these fixes.

---

## Low-Cost and Net-Faster Graphical Improvements

### GFX-01 Interleaved Gradient Noise and Rotated Vogel-Disk Shadow PCF

`swtor_shadow_dither_xy` in [swtor_lighting.wgsl](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/swtor_lighting.wgsl#L326-L359) uses a repeating 5x7 integer modulo pattern (`col % 5`, `row % 7`) with cascading `if/else if` branches, creating visible grid stippling on shadow edges. Replacing it with Interleaved Gradient Noise rotating a 7-tap Vogel disk on cascade 0 (and dropping far cascades to 1 to 3 taps) produces smoother penumbrae and eliminates the integer modulo branches.

### GFX-02 Soft 4-Tap Hardware PCF on Indoor Spot Lamp Shadows

Indoor spot lamp shadows currently use Bevy's 1-tap `Hardware2x2` filter, making close-up indoor shadows look noticeably sharper and blockier than outdoor sun shadows. Running a 4-tap Interleaved Gradient Noise PCF kernel on the 1 to 4 active spot lights (gated by `SR-01` on `N·L > -0.1` and `min_shadow < 0.999`) softens indoor shadows to match outdoor sun shadows at minimal cost.

### GFX-03 Screen-Space Contact Shadows Using the Existing Depth Prepass

Removed on 2026-12-29. SWTOR has no such effect. Once grass was in the depth prepass, the effect drew dark strips on the ground at the foot of every tuft. The original proposal follows.

Because `MainCamera` already renders a full-resolution `DepthPrepass`, a 6-to-8-step screen-space raymarch along the sun direction for pixels within `15 m` to `20 m` (gated on `N·L > 0.0` and `shadow > 0.05`) adds micro-shadows on character faces, collars, armor seams, grass blades, and small props under `2.5 m` that carry `NotShadowCaster`. It also hides peter-panning caused by `shadow_normal_bias: 1.6`.

### GFX-04 Karis-Averaged Extraction and Progressive Tent-Filter Bloom

Replacing `fs_extract`'s 4-tap box downsample in [swtor_bloom.wgsl](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/swtor_bloom.wgsl#L35-L55) with a Karis-weighted downsample at 1/4 resolution eliminates single-pixel specular and lightsaber firefly flickering. Replacing the 24-tap full-resolution `fs_composite` with progressive tent-filter upsampling across the 1/16, 1/8, and 1/4 buffers yields cleaner halos while cutting full-resolution texture bandwidth by 4x to 6x.

### GFX-05 Specular Anti-Aliasing in World and Character Shaders

Because `Msaa::Off` is active, metallic ship corridors and distant armor shimmer on grazing highlights. Clamping specular power using geometric normal derivatives (`dpdx(N)` and `dpdy(N)`, Toksvig/Kaplanyan variance clamping) inside `swtor_lighting.wgsl` and `swtor_char_lighting.wgsl` eliminates specular aliasing for roughly 6 ALU ops and zero texture fetches.

### GFX-06 SMAA Anti-Aliasing and Anisotropic Filtering Rebalance

Bevy 0.19 provides `Smaa`, which preserves fine armor trim, foliage, and hair edges better than `Fxaa::default()` without introducing TAA ghosting or SSAO noise. Raising `terrain_image` in [area_stream.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/openhero/src/area_stream.rs#L731-L738) from `anisotropy_clamp: 1` to `8` sharpens grazing terrain and water normals, while lowering non-color masks and normals in [materials.rs](file:///run/media/system/HD2/working%20files/OpenHero/crates/viewer/src/materials.rs#L1587) from `16` to `8` balances texture-fetch bandwidth.

### GFX-07 Smooth Grass Distance Fade, Intermediate Terrain LODs, and Seam Fix

Adding a smooth distance fade in `vegetation.wgsl` removes hard grass chunk popping while allowing default grass reach to tighten from `60 m` to `45 m`–`50 m`. Enabling intermediate `.hms` terrain LODs removes the `100 m` terrain pop while cutting mid-range triangle counts, and fixing `terrain_splat.wgsl`'s non-uniform `textureSample` with `textureSampleGrad` removes 2x2 quad seam artifacts along texture blend boundaries.

---

## Complete Audit Coverage Inventory

### Current Shadow Quality Presets and Defaults

Defined in `crates/input/src/options.rs:529-588`, `crates/tuning/src/sets.rs:59-61`, and `crates/openhero/src/scene_setup.rs:115-190, 336-515`:

- **Low:** `DirectionalLightShadowMap { size: 1024 }`, `3` cascades, no lamp shadows, `PointLightShadowMap` unset (Bevy default `1024`).
- **Medium (default):** `DirectionalLightShadowMap { size: 1024 }`, `4` cascades, a shadow for every casting lamp in reach (none on the Low and Medium graphics presets), `PointLightShadowMap` unset (Bevy default `1024`).
- **High:** `DirectionalLightShadowMap { size: 2048 }`, `4` cascades, a shadow for every casting lamp in reach (none on the Low and Medium graphics presets), `PointLightShadowMap` unset (Bevy default `1024`).
- **Directional cascade bounds:** `shadow_distance` default `140 m` (range `40..=500 m`), `minimum_distance: 0.1 m`, `first_cascade_far_bound: 9.1 m` at `140 m`, `overlap_proportion: 0.1`.
- **Biases and filtering:** directional `shadow_depth_bias: 0.02`, `shadow_normal_bias: 1.6`; room lamps use a constant bias that grows with the lamp's distance from the area's origin (`lamp_shadow_constant_bias`) and a slope bias of `-3.5`; `lamp_shadow_reach: 30.0 m`; `ShadowFilteringMethod` unset (Bevy default `Hardware2x2` for local lights, custom 7-tap dithered PCF for directional lights).

### All 28 3D Material Pipelines and 1 UI Material

- **Bevy built-in (1):** `StandardMaterial`
- **`crates/viewer/src/` (22):** `UberMaterial`, `UberHueableMaterial`, `SkinMaterial`, `HairMaterial`, `EyeMaterial`, `GarmentMaterial`, `GarmentScrollingMaterial`, `CreatureMaterial`, `AtlasCharMaterial`, `VegetationMaterial`, `WaterMaterial`, `GlassMaterial`, `IceMaterial`, `SkydomeMaterial`, `OpacityFadeMaterial`, `HmsTerrainMaterial`, `TerrainSplatMaterial`, `HologramMaterial`, `ForceGhostMaterial`, `AnimatedUvMaterial`, `AnimatedVfxMaterial`, `AnimatedFlipbookMaterial`
- **`crates/viewer_bodies/src/` (5):** `SoftParticleMaterial`, `ProjectorDecalMaterial`, `BlasterBoltMaterial`, `PostAccumBlendMaterial`, `DistortionMaterial`
- **UI material (1):** `GlowMaterial` (`crates/openhero/src/hover_glow.rs`)

### All 35 Audited WGSL Shaders

- **Shared lighting libraries (2):** `swtor_lighting.wgsl`, `swtor_char_lighting.wgsl`
- **World surface shaders (8):** `uber.wgsl`, `terrain_hms.wgsl`, `terrain_splat.wgsl`, `vegetation.wgsl`, `water.wgsl`, `glass.wgsl`, `ice.wgsl`, `skydome.wgsl`
- **Character surface shaders (9):** `skin.wgsl`, `hair.wgsl`, `eye.wgsl`, `garment.wgsl`, `garment_scrolling.wgsl`, `creature.wgsl`, `uber_hueable.wgsl`, `atlas_char.wgsl`, `atlas_char_prepass.wgsl`
- **Special, VFX, and unlit shaders (11):** `opacity_fade.wgsl`, `hologram.wgsl`, `force_ghost.wgsl`, `animated_flipbook.wgsl`, `animated_uv.wgsl`, `animated_vfx.wgsl`, `blaster_bolt.wgsl`, `distortion.wgsl`, `post_accum_blend.wgsl`, `projector_decal.wgsl`, `soft_particle.wgsl`
- **Post-processing and UI shaders (5):** `swtor_bloom.wgsl`, `colorcube.wgsl`, `hologram_post.wgsl`, `force_ghost_post.wgsl`, `hover_glow.wgsl`

### Already-Optimized Paths Verified Clean

- **No double PBR lighting:** `apply_pbr_lighting` is absent from all 35 WGSL shaders.
- **Cached ColorCube LUT pass:** `ColorCubePlugin` uses `ComponentUniforms` and a 2-slot `ColorCubeBindGroupCache`.
- **Pipeline warmup:** `BlitWarmupPlugin` pre-specializes 24 `BlitPipeline` variants at startup.
- **Environment map settle:** `settle_environment_map` removes `GeneratedEnvironmentMapLight` after 5 drawn frames.
- **Snapshot-gated portraits:** `Portrait::Player` and `Portrait::Target` remain inactive between target changes and 3-second refreshes, with `shadow_maps_enabled: false`.
- **Main Flash HUD transport:** `SharedRenderGpu` draws directly into Bevy's HUD `GpuImage` via `GpuBlitter::blit_into` with zero CPU readback.
- **Compacted `.gr2` indices:** `model::bevy_submesh` already compacts vertices and uses `Indices::U16`.
