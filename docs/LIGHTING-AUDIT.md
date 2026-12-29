# SWTOR Lighting and Shader Findings

> This is a record of 2026-12-04, not the current state. Some items it calls open are done: lamp profiles and lens textures are drawn, and lamp types and shadow settings are read. The other open items were not checked again. See [SWTOR-LIGHTING-PARITY-GAPS.md](SWTOR-LIGHTING-PARITY-GAPS.md) for the current state.

This document records the lighting audit and shader findings completed on 2026-12-04 and merged into `main` at commit `0767bbd`. The audit checked the `SWTOR-Slicers` repositories (`WikiPedia` and `ZG-SWTOR-Tools`) first and then inspected five live areas from the install (`spc_ps_jedi_knight`, `story_flashpoint_korriban`, `stronghold_dromund_kaas`, `story_flashpoint_tython`, and `pvp_arena_tatooine`). Those five areas cover 111 rooms, 24,207 placed instances, 549 placed `.lit` lamps, and 985 unique models.

## Area Lighting Profiles in area.dat

Section 3 of `area.dat` stores one length-prefixed settings blob per room profile. Across the five audited areas, `area.dat` contains 61 distinct lighting keys. OpenHero reads these keys in `crates/swtor_world/src/lighting.rs` and applies them in `crates/viewer_lighting/src/lib.rs`.

The following profile settings are parsed and active in OpenHero.

- Core light rig settings include `static_light_model` (`textured` or `three_point`), `static_light_front`, `static_light_side`, `static_light_back`, `static_light_intensity`, `light_azimuth`, `light_polar`, `cast_directional_shadows`, `is_outdoor`, and `rimlight_intensity`.
- Environment and colour settings include `illumination_map`, `environment_map`, `color_lookup_table`, `skyscene_room`, and `skyspec_intensity`.
- Fog and draw distance settings include `static_fog_start`, `static_fog_ramp`, `static_fog_min`, `static_fog_max`, `static_fog_colors`, `static_fog_color_sky`, and `static_clip_distance`.
- Bloom settings include `bloom_intensity`, `emissive_bloom_intensity`, `specular_bloom_intensity`, and `specular_bloom_cutoff`.
- Scrolling cloud and gobo shadow settings include `enable_scrolling_light_textures`, `texture_scrolling_map`, `texture_tile_rate`, `texture_u_scroll_speed`, `texture_v_scroll_speed`, `texture_ping_pong_time`, `texture_ping_pong_u_speed`, `texture_ping_pong_v_speed`, `mask_scrolling_map`, `mask_tile_rate`, `mask_u_scroll_speed`, `mask_v_scroll_speed`, `mask_ping_pong_time`, `mask_ping_pong_u_speed`, `mask_ping_pong_v_speed`, `final_brightness`, and `final_contrast`.

The remaining unread keys are lower-priority or metadata fields. They include `diffuse_bloom_intensity`, `diffuse_bloom_cutoff`, `skybox_bloom_intensity`, `skybox_bloom_cutoff`, `static_fog_colors_start`, `static_fog_colors_end`, `static_fog_color_min_spec`, `static_fog_color_use_default_min_spec`, `static_light_ambient`, `static_light_diffuse`, `static_clip_extended`, `default_minimap`, `modified_by`, and `timeline` (`envmaterial_index` is now used to order `.emt` environment blends, and `5c65814` updated outdoor `ramp()` / sun-elevation handling).

## Placed Light Properties in room.dat

Every `\engine\light.lit` instance carries 23 lighting properties beyond its transform and parent link. `SWTOR-Slicers` does not publish a binary property-ID table for `.lit` nodes, so we identified fields by comparing values across all 549 placed lamps in the five audited areas.

OpenHero reads 8 of the 23 properties in `crates/swtor_world/src/lighting.rs`.

| Property ID | Constant | Type | Status | Meaning |
| --- | --- | --- | --- | --- |
| `0xa67ae663` | `LAMP_COLOUR` | `vec4` | Verified | Linear RGBA colour of the lamp. |
| `0xbc68cff3` | `LAMP_INTENSITY` | `string` | Verified | Intensity multiplier stored as decimal text. |
| `0x429c878a` | `LAMP_PROFILE` | `string` | Verified | Light profile name. Parsed into `Lamp`, not yet sampled in a shader. |
| `0x3b92d7b4` | `LAMP_FALLOFF` | `string` | Verified | Falloff curve value. Used to shape each spotlight's inner cone angle. |
| `0x6c84a1cd` | `LAMP_LENS` | `string` | Verified | Lens texture path such as `art/lights/lum_round`. Parsed into `Lamp`, not yet projected. |
| `0xea6e4f13` | `LAMP_CONE_ANGLE` | `f32` | Inferred | Outer cone half-angle in radians. Values across the 549 lamps fall in `0.707` to `1.0`. |
| `0x6cb280ce` | `LAMP_PENUMBRA` | `f32` | Inferred | Penumbra ratio between `0.0` and `1.0` that softens the spotlight edge. |
| `0x16e929fd` | `LAMP_SECONDARY_INTENSITY` | `string` | Inferred | Secondary intensity multiplier stored as decimal text such as `"0.5"` to `"1"`. |

The other 15 properties remain unread. They consist of 4 float fields (`0x1be9d670`, `0x00e272d3`, `0x8fbc0a98`, `0xcf95209d`), 10 boolean flags (`0x01cdb4fd`, `0x0d59b255`, `0x26794861`, `0x279a7732`, `0x373e229e`, `0x3902c81a`, `0x3ee0998e`, `0x925224ae`, `0xb37cb64c`, `0xc5b29609`, `0xdbcfd77f` — 11 flags total in the raw scan), and 1 group property (`0x36a29a30`). Based on HeroEngine `LightNode` schemas, those unread fields likely encode omni versus spotlight type, per-lamp shadow casting, room restriction, and lighting masks for characters, props, and terrain.

## Engine Room and Lighting Assets

The five audited `area.dat` files declare 8 special `\engine\*` asset types related to lighting, visibility, or reflections.

- `\engine\light.lit` places static room lamps. OpenHero reads 549 instances across the audited areas and spawns them as room-scoped spotlights.
- `\engine\portal.p` defines doorway links between rooms. Across the audited areas, 217 portal instances carry the string `"<room_id> <room_name>"` in property `0xb04139fd` (`PORTAL_TARGET`). OpenHero builds an undirected room adjacency graph from these portals in `room_portals_from` and uses it to scope active room lamps without wall bleed.
- `\engine\fxplaceable.fxp` places area visual effects such as torches, consoles, and holograms. Across the audited areas, 960 instances carry an `.fxspec` name in property `0xc2676f38` (`FX_PLACEABLE_SPEC`). OpenHero resolves those `.fxspec` files through `swtor_world::fx::resolve` and spawns their `_fxLightList` entries as room-scoped `PointLight` entities (`FxAreaLamp`).
- `\engine\enviroregion.env` and `\engine\roombound.rbd` are declared in `area.dat` headers, but all five audited areas had zero placed instances of either asset.
- `\engine\flare.fla`, `\engine\projector.ext`, and `\engine\mirror.mir` are not implemented yet. They correspond to lens flares, projected decals or gobos, and planar reflection mirrors.

## Room Lighting Transitions and Lamp Scoping

Testing on the Jedi Knight ship (`spc_ps_jedi_knight`) uncovered three root causes of lighting pops and wall bleed. All three are now fixed in `crates/swtor_world/src/lighting.rs` and `crates/viewer_lighting/src/lib.rs`.

- Space-windowed ship rooms such as `spc_ps_jedi_int_cockpit` set `is_outdoor=true`, `cast_directional_shadows=false`, and `light_polar=179` (pointing past the horizon). OpenHero previously treated `is_outdoor=true` as sunlit daylight, which rotated the key light when entering the cockpit. `has_outdoor_sun` now requires a sun above the horizon before enabling outdoor daylight mode.
- `room_zones_from` previously duplicated the exterior profile (`spc_ps_jedi_ext`) as an area-wide fallback box, while 90%-trimmed `props_box` room bounds left small gaps at doorways. Walking through a doorway briefly fell into the exterior profile. `room_zones_from` now restricts the area-wide fallback to unmatched outdoor profiles, and `zone_at_iter` adds `INDOOR_DOORWAY_MARGIN_M = 4.5` metres around indoor room boxes.
- High-intensity lamps in adjacent rooms bled through solid bulkheads (for example, the 3.0-strength gold reactor lamp in `spc_ps_jedi_int_engine` shone into `spc_ps_jedi_int_lounge`), and a tight global lamp cap caused lamps to pop in and out as the player moved. Scoping active lamps by `\engine\portal.p` adjacency, raising the lamp limit to 96 (later set to the game's own 45, with the game's own ranking), keeping `lamp_shadows_near` at 4 with distance hysteresis, and smoothing lamp intensity via `RoomLamp::fade` removed both the bleed and the pop-in while preserving 60 fps.
- The runtime audit also synced `DirectionalLight::shadow_maps_enabled` during room transitions, cached lighting environment variables in `OnceLock`, limited `CharacterKeyLight` to cutscenes, reduced exploration `CharacterRimLight` to `0.35x`, skipped converged Bevy change-detection writes, and tagged clutter props smaller than `0.30` m half-extents with `NotShadowCaster`.

## Material Inputs and HeroEngine Shaders

Across the five audited areas, `tor lights` flagged 57 unread `.mat` inputs. The highest-impact lighting, reflection, and animation inputs are now wired in `crates/fmt_swtor/src/mat.rs`, `crates/swtor_world/src/materials.rs`, and `crates/viewer/`.

- `ReflectionBlurIntensity`, `ReflectionContrast`, and `ReflectionSpecInfluence` (840 materials each) now adjust roughness and reflectance for environment cubemap reflections.
- `UvScaling` (640 materials) and `UVScaling` (234 materials) now scale material UVs.
- `AnimatedUV` now supports pivot rotation (`animTexRotationSpeed0` and `animTexRotationPivot0`).
- `viewer::saber` replaces four stacked cylinders with one rounded additive capsule (`0.018` m radius, `1.0` m length) using a tight white core (`0.62..0.82`) over saturated plasma (`0.35..0.78`) and halo (`0.0..0.45`) ramps at emission strength `3.0`.
- `viewer::hologram` implements Fresnel edge glow, scrolling scanlines, and flicker for `CutsceneEvent::HologramMode`, saving and restoring actor materials on exit.
- `viewer::terrain_hms` blends up to three `.emt` area layers (flat ground with unpacked normals, macro accent variation, and steep-slope cliff rock) on `.hms` terrain.
- `HairC` now loads `DirectionMap` into `hair.wgsl` (bindings 101 and 102) to orient Kajiya-Kay strand highlights. We also verified against `HeroEngine_Shaders.expr.txt` (`NormalAndAlphaFromSwizzledTexture` + `SetAlphaMode` + `MixShader`, where `0` is opaque and `1` is transparent) that `dds::with_opacity` (`255 - red`) is already in the right direction.
- `viewer::vegetation` adds backlit leaf translucency and sky-wrap fill for `Vegetation` and `Grass` `.mat` props.

## Open Items for Future Work

- Every one of the 985 unique `.gr2` area models across the five audited areas carries a `UV2` channel. OpenHero currently decodes only `UV0`. Checking whether SWTOR ships per-room baked lightmap textures or uses `UV2` for `.emt` and detail blends remains open.
- Decoding the remaining 15 `.lit` properties (especially omni versus spotlight type and per-lamp shadow flags) would improve fixture accuracy further.
- Optional shader items left deferred include `SkinB` `AnimatedWrinkleMap` blending, the `Creature` shader, optional Uber Phong gloss-to-roughness conversion, and `\engine\flare.fla`, `\engine\projector.ext`, and `\engine\mirror.mir`.
