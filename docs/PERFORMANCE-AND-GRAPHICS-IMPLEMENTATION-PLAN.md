# OpenHero Performance and Graphics Implementation Plan

> This is a plan from December 2026, not the current state. Its first item is done: the shaders find their lamps through a light grid. GPU-compressed textures are done too. The other items were not checked. Source paths were updated after crates were split. Line numbers are from the review date. See [SWTOR-LIGHTING-PARITY-GAPS.md](SWTOR-LIGHTING-PARITY-GAPS.md) and [STATUS.md](STATUS.md) for the current state.

Every finding below was verified directly against the source code in OpenHero. All recommended changes preserve full visual and gameplay quality. Every item works with the existing Bevy `0.19.1` feature set in `Cargo.toml:34-61`, emits no AVX2 instructions, and requires no changes to `RUSTFLAGS`, the linker, or outside-crate build profiles. Two items that involve minor visual tradeoffs are separated into an optional section at the end so they are not mixed with lossless work.

---

## Phase 1 Critical Frame-Time Fixes

These two changes remove the largest GPU and CPU bottlenecks in populated hubs, ships, and combat zones.

### Local Light Shader Culling and Clustering

Every fragment in ten world and character shaders currently loops linearly over every active lamp in `swtor_local_lights` up to `MAX_LOCAL_LIGHTS = 1024`. Eight character and hueable shaders (`crates/viewer/src/skin.wgsl:443-450`, `crates/viewer/src/garment.wgsl:362-369`, `crates/viewer/src/garment_scrolling.wgsl:352-359`, `crates/viewer/src/hair.wgsl:371-379`, `crates/viewer/src/eye.wgsl:351-358`, `crates/viewer/src/creature.wgsl:373-380`, `crates/viewer/src/uber_hueable.wgsl:331-338`, and `crates/viewer/src/atlas_char.wgsl:540-574`) never call `swtor_listed_light_reaches`, so they perform nine `Rgba32Float` `textureLoad` calls per lamp on every character pixel. In addition, `crates/viewer/src/uber.wgsl:193-209` and `crates/viewer/src/terrain_splat.wgsl:192-211` recompute `normalize(pbr_input.N)`, `normalize(pbr_input.world_normal)`, and `normalize(pbr_input.V)` inside the loop and run the loop even on `fully_fogged` pixels. When a light casts shadows, `swtor_fetch_local_shadow` in `crates/viewer/src/swtor_char_lighting.wgsl:1121-1182` also scans Bevy's clustered light list by position distance (`dot(d, d) < 0.04`). Meanwhile, `crates/openhero/src/scene_setup.rs:582-621` spawns both a `SwtorLocalLightSource` and a Bevy `PointLight` or `SpotLight` for every lamp, so Bevy clusters up to 96 lights every frame even though only `crates/viewer/src/glass.wgsl:140`, `crates/viewer/src/ice.wgsl:100`, and the active shadow casters read Bevy's list.

Implement this in two steps.

1. Add `swtor_listed_light_reaches` and an early surface-bit check to all eight character and hueable shaders. Hoist the `N`, `world_normal`, and `V` normalizations out of the light loop in `uber.wgsl` and `terrain_splat.wgsl`, and skip the local-light loop when `fully_fogged` is true.
2. Build a coarse spatial light index (either by unifying onto Bevy's clustered-forward light IDs or by adding a compact spatial grid texture updated in `crates/viewer_lighting/src/lib.rs:1970-2035`) so fragments only evaluate lights whose bounds overlap their cluster. Pack the matched Bevy shadow-light index directly into `GpuSwtorLocalLight` to remove the nested cluster scan in `swtor_fetch_local_shadow`. Migrate `glass.wgsl` and `ice.wgsl` to read the unified light list and attach Bevy `SpotLight` components only to the active shadow casters.

### Off-Screen Character Frustum Culling Fix

In `animate_skinned_bodies` at `crates/viewer_bodies/src/lib.rs:5962-5965`, `posed_once` clears itself whenever its length exceeds 256. In any hub or zone with more than 256 characters, `posed_once.clear()` fires every frame, sets `first_pose = true`, forces `on_screen = true`, and defeats `ViewVisibility` frustum culling for every off-screen character.

Replace the `posed_once` `HashSet` with a `posed_once: bool` field on `SkinnedBody`. That eliminates the cap, removes the `HashSet` lookup, and cleans itself up automatically when an entity despawns.

---

## Phase 2 High-Impact GPU and Texture Pipeline Fixes

These changes cut VRAM usage, texture bandwidth, and per-pixel shadow ALU cost without changing rendered pixels.

### GPU-Compressed Texture and Terrain Pipeline

`fmt_swtor::dds::read_gpu` in `crates/fmt_swtor/src/dds.rs:52-158` only supports `BC1`, `BC3`, and `BC5`. Any `BC2`, `BC4`, or `BC7` texture falls back to CPU software decompression and uncompressed RGBA8 upload, which increases load CPU time and inflates VRAM by four to eight times. In `crates/viewer_area/src/area_stream.rs:1431-1514` and `crates/viewer/src/terrain_splat.rs:41-43`, `terrain_layer_pixels` decodes every terrain diffuse and gloss layer to uncompressed 512x512 RGBA8, builds CPU mipmaps, and uploads an unused ~40 MB `gloss_layers` texture array that `crates/viewer/src/terrain_splat.wgsl:52-55` never samples. Similarly, `terrain_image` in `crates/viewer_area/src/area_stream.rs:1203-1244` always CPU-decompresses water normals, `AreaEnvBlends` normals, fallback terrain, and grass into RGBA8 even though water and `AreaEnvBlends` normals are already native DXT5nm (`BC3`).

1. Add `Bc2`, `Bc4`, and `Bc7` variants to `GpuFormat` and `dds::read_gpu` in `crates/fmt_swtor/src/dds.rs:52-158`, and pass the configured `max_side` cap into `raw_gpu` in `crates/swtor_world/src/materials.rs:1318-1370`.
2. Remove the unused `gloss_layers` RGBA8 upload until Phase 5 wires up BC-compressed terrain gloss and normal arrays.
3. Pack terrain diffuse layers directly as GPU-compressed `Bc1RgbaUnormSrgb` or `Bc3RgbaUnormSrgb` `D2Array` slices from `dds::read_gpu`, selecting the 512x512 mip directly when the source is 512 or larger and falling back to preallocated `viewer::mips::half` only on format mismatch.
4. Update `terrain_image` to upload non-cutout diffuse maps and raw DXT5nm normal maps (`unpack_normal == false`) directly via `dds::read_gpu` and `viewer::dds::compressed_image`. Keep CPU `viewer::mips::chain(..., true)` only for alpha-cutout grass sheets, and use `chain_normal` plus `BC5` when `unpack_normal == true`.

### Contact Shadow and PCF Shadow Shader Math

Three shadow routines perform redundant per-pixel matrix multiplies and trigonometry on every frame.

1. In `swtor_contact_shadow` at `crates/viewer/src/swtor_lighting.wgsl:652-687` and `crates/viewer/src/swtor_char_lighting.wgsl:791-832`, project `clip_start = view.clip_from_world * vec4(world_pos, 1.0)` and `clip_end = view.clip_from_world * vec4(world_pos + L * max_ray_len, 1.0)` once before the six-step loop. Interpolate `mix(clip_start, clip_end, t)` inside the loop to eliminate five of six `mat4x4 * vec4` multiplies per near-camera pixel with identical math.
2. In `swtor_fetch_spot_shadow_pcf4` at `crates/viewer/src/swtor_lighting.wgsl:250-280` and `crates/viewer/src/swtor_char_lighting.wgsl:1089-1119`, transform `world_position` into spot shadow UV and depth once, then apply the four-tap Vogel-disk offsets in shadow-map UV space instead of calling `shadows::fetch_spot_shadow` four times. (Superseded. `swtor_fetch_lamp_shadow` in `swtor_char_lighting.wgsl` now reads a lamp's own map with seven samples.)
3. In `swtor_sample_cascade_pcf7` and `pcf3` at `crates/viewer/src/swtor_lighting.wgsl:447-490` and `crates/viewer/src/swtor_char_lighting.wgsl:675-728`, replace runtime `cos`, `sin`, and `sqrt` calls inside the loops with compile-time `const VOGEL_7`, `const VOGEL_3`, and `const VOGEL_4` arrays.

---

## Phase 3 High-Impact Main-Thread CPU and Hitch Fixes

These changes eliminate per-frame allocations, spin-sleeps, redundant bone/AABB calculations, and synchronous main-thread I/O hitches.

### Lighting CPU and Upload Churn

1. In `sync_swtor_local_lights` at `crates/viewer_lighting/src/lib.rs:1970-2035` and `crates/viewer/src/swtor_lights.rs:106-139`, reuse a `Local<Vec<GpuSwtorLocalLight>>` scratch buffer and write active light columns `0..count` (plus zeroing `count..prev_count` and updating pixel `(0, 9)`) in-place into `image.data`. Quantize fade deltas so sub-`1/255` changes do not trigger a 160 KB texture upload every frame.
2. In `sync_swtor_ramp` at `crates/viewer_lighting/src/lib.rs:720-742` and `crates/viewer_lighting/src/lib.rs:885-935`, pre-index `room_key -> zone_idx` on area load to remove the O(rooms x zones) linear search and per-frame lowercase `String` allocations. Gate the shadow-tier scan on `tier_changed || ramps_changed || area_changed`, and write the 288-byte ramp uniform in-place only for rooms whose values actually changed.
3. In `shadow_near_lamps` at `crates/viewer_lighting/src/lib.rs:1630-1639` and `crates/viewer_lighting/src/lib.rs:1787-1827`, precompute `outdoor_rooms` and `known_indoor_rooms` once when `AreaLighting` loads (which also fixes `update_room_lighting` at `crates/viewer_lighting/src/lib.rs:2125-2135`). Cache `reachable_rooms` in a `Local<HashSet<String>>` inside `if needs_reselect`, move `view_proj` inside `if needs_reselect`, and skip the `fx_lamps` block when `fx_lamps.is_empty()`.

### Character Animation, Skinning, and Particle Culling

1. In `animate_skinned_bodies` at `crates/viewer_bodies/src/lib.rs:6372-6644` and `crates/viewer_bodies/src/driven.rs:2378-2381`, set `use_body_scratch = true` for a `Driven` character only when it has an active animation layer (`fade`, `overlay`, `turn`, `full`, `full_prev`, or `upper`). Idle combat NPCs can then share the `posed` cache keyed by stance `AnimationSet` pointer and quantized phase, and `self.last` only needs a snapshot on stance transitions or active driving.
2. In `Driven::ask`, `play_script_actions`, `play_blow`, `react`, and `asks_from_events_at` at `crates/viewer_bodies/src/driven.rs:1590-2465`, borrow `&set.folder` and `&set.skeleton` instead of cloning the full 120-to-200-bone skeleton on every combat hit. Cache combat and death clip lengths once per `(folder, stance)`, and skip pushing `Ask::Fight` when `driver.stance()` is already `Stance::Combat(_)`.
3. In `bind_skins` at `crates/viewer_bodies/src/lib.rs:5119-5130`, avoid attaching `DynamicSkinnedMeshBounds` to every individual armor piece on a character, which currently recomputes the full skeleton AABB eight to twelve times per character per frame. Compute one shared `Aabb` per `SkinnedBody` in `animate_skinned_bodies` from its posed joint transforms and write it to the character's pieces when the character moves.
4. In `step_particle_systems` and `upload_ribbon` at `crates/viewer_fx/src/fx/particle_sim.rs:1884-2147`, cull off-screen and beyond-range ambient `FxParticleSystem` entities from `draw` and GPU mesh uploads while still advancing age and stop state. Track `was_visible: bool` on `FxParticleSystem` and `TrailState` so `Visibility` changes are only issued on transitions, and reuse a `Local<Vec<Entity>>` for orphan checks.

### Flash HUD and Nameplate Frame Pacing

1. In `HudThread::wait_nameplates_handled` at `crates/flash_hud/src/thread.rs:455-462`, replace the 200-microsecond `std::thread::sleep` spin loop with a `Mutex<u64>` and `Condvar` notified by `run_nameplates` via `wait_timeout_while`.
2. In `NameplateMovie::sync` at `crates/flash_hud/src/nameplates.rs:288-341` and `crates/flash_hud/src/thread.rs:857-916`, diff incoming nameplate entries against cached previous entries with screen coordinates quantized to 0.5 pixels. Only call `sync_nameplate` for changed entries, only set `self.dirty = true` on real changes or `player.needs_render()`, and reuse scratch collections.
3. In `LiveBlitter::draw` at `crates/flash_hud/src/live_image.rs:124-171`, cache `(src_texture, src_view, bind_group)` and per-target `TextureView` objects, invalidating only when the texture handle changes. Only redraw `LiveBlitter` when the 3D preview frame actually updated.
4. In `crates/flash_hud/src/lib.rs:1765-1848`, gate the `fix_stretched_edit_texts` tree walk inside `render_to_gpu`, `render_to_gpu_into`, and `render_into` on `self.panel_fixup_until.is_some()` so it does not walk all 42 sub-movies every fourth draw forever.

### Simulation, Audio, and Cutscene Hitches

1. In `crates/sim/src/lib.rs:1625-1633`, `crates/sim/src/ai.rs:475`, and `crates/sim/src/aura.rs:845-877`, add a per-unit aura index or a `has_active_auras: bool` flag on `Unit` updated in `apply_aura` and `expire_auras`. That turns the 40 Hz O(N_units x N_auras) scans into O(1) for unaffected units and O(unit_auras) for affected units.
2. In `lip_sync` at `crates/viewer_bodies/src/lib.rs:5271-5300` and `film` at `crates/viewer_talk/src/lib.rs:1211-2496`, preload the reachable cutscene cast, `Director`, gesture clips, and FaceFX lines on `AsyncComputeTaskPool` when a conversation opens or one node ahead. Cache missing `.fxa` body types in a `HashSet<String>` so droids and creatures do not re-query `.tor` archives on every dialogue line.
3. In `crates/fmt_swtor/src/wwise.rs:141-166`, cache parsed `ww2ogg::CodebookLibrary` instances in `OnceLock`, try SWTOR's predominant `aotuv` codebook first, and validate Vorbis headers plus the initial audio packets instead of decoding the entire track to PCM.

---

## Phase 4 Multi-Core Scheduling and Steady-State Efficiency

These changes recover multi-core CPU parallelism, shrink steady-state RAM, and remove small per-frame wastes across every crate.

### Parallel Update Stage Scheduling

`crates/viewer/src/stages.rs:42-55` chains all nine `Update` stages sequentially (`Window -> Loading -> Input -> Cutscene -> World -> Lighting -> Hud -> Animation -> Audio`). That forces Bevy's multi-threaded scheduler to serialize stages that have disjoint component and resource access.

Audit the data dependencies between `Lighting`, `Hud`, `Animation`, and `Audio` after `World`, and relax unnecessary sequential edges so Bevy can run independent stages in parallel across worker threads.

### Post-Process and VFX Shader Efficiency

1. In `crates/viewer/src/swtor_bloom.rs:344-366` and `crates/viewer/src/swtor_bloom.wgsl:68-182`, switch all eight fullscreen overwrite passes from `LoadOp::Clear` to `LoadOp::DontCare`, pair bilinear taps in `fs_blur` to drop from seven taps to five with identical output, and fuse gamma into the single sRGB conversion block in `fs_composite`.
2. In `crates/viewer/src/force_ghost.rs:869-882` and `crates/viewer/src/force_ghost_post.wgsl:34-52`, precompute bilinear-paired Gaussian tap offsets and weights to cut 17 taps per pass down to nine, and insert `ForceGhostPostComposite` only when `!has_comp || settings.is_changed()`.
3. In `crates/openhero/src/hover_glow.wgsl:25-37`, add `if here >= 0.999 { discard; }` before the 24-tap ring loop to skip opaque interior pixels.
4. In `crates/viewer/src/animated_uv.wgsl:164-170`, guard `fresnel_texture` sampling with `if layers.scroll2.z > 0.001`. In `crates/viewer/src/animated_vfx.wgsl:147-156`, fast-path `apply_hsla` when `abs(hsla.x) < 1e-4 && abs(hsla.y - 1.0) < 1e-4`.

### World Streaming, Memory, and Settings Hygiene

1. In `grass::stream` at `crates/viewer_area/src/grass.rs:200-316`, gate the chunk scan on camera movement (`last_eye` squared distance of at least 16.0), `reach` change, or non-empty `pending`, and reuse `Local<Vec<...>>` scratch buffers.
2. In `materials::add_image` at `crates/viewer/src/materials.rs:1833-1839`, replace the hardcoded `16` with `crate::capped_anisotropy(16)` so GPU-compressed world textures honor the user's Texture Anisotropy setting.
3. In `crates/viewer/src/materials.rs:1126-1131` and `crates/viewer/src/uber.rs:942-975`, stop retaining uncompressed RGBA8 gloss buffers in `WORLD_GLOSS` for static world props. Register only weapon and equippable paths, or store the archive path and decode on demand, saving 100 to 300+ MB of RAM on large planets.
4. In `encode_bc4_block` and `encode_rgba_mips_to_bc5` at `crates/viewer/src/materials.rs:1844-1922`, preallocate `out` to the exact mip-chain byte length and replace the 16x8 inner search loop with O(1) integer division and an 8-byte lookup table `[1, 7, 6, 5, 4, 3, 2, 0]`.
5. Cache all per-frame `std::env::var` and `std::env::var_os` lookups in `OnceLock` across `crates/viewer/src/lib.rs:285-290`, `crates/openhero/src/scene_setup.rs:175`, `crates/viewer_area/src/area_switch.rs:344`, `crates/viewer_area/src/uploads.rs:55-82`, `crates/flash_hud/src/bridge.rs:121-143`, `crates/flash_hud/src/thread.rs:1241`, and `crates/flash_hud/src/collections.rs:76-80`.
6. In `crates/openhero/src/graphics.rs:251-335`, early-return in `force_shadows_off` when shadows are enabled and no entity carries `ShadowsForcedOff`, and gate `sync_graphics` and `sync_upscaler` on `game.is_changed() || !added_cameras.is_empty()`.
7. Wrap `GlassMaterialExt`, `OpacityFadeMaterialExt`, and `AnimatedUvExt` in `Bindless<...>` (`crates/viewer/src/glass.rs:29`, `crates/viewer/src/opacity_fade.rs:28`, `crates/viewer/src/animated_uv.rs:79`) to allow Bevy draw batching across materials, and add material deduplication plus `upgrades::prune` to `crates/viewer/src/water.rs:150-267`.

### Archive I/O, Audio, Console, and HUD Hygiene

1. In `tor_vfs::myp::read` at `crates/tor_vfs/src/myp.rs:241-251`, reuse a `thread_local! RefCell<Box<DecompressorOxide>>` and inflate directly into a single preallocated `vec![0u8; e.size as usize]`.
2. In `GameData` at `crates/flash_hud/src/game/mod.rs:124`, store `Arc<tor_vfs::Install>` without a `Mutex` so background icon prefetching does not block HUD archive reads. Clear `GameData::movies` in `clear_startup_caches()` and cap `GameData::images` with an LRU limit (`crates/flash_hud/src/game/mod.rs:130-135, 396-539`).
3. In `flash_hud::bridge` at `crates/flash_hud/src/bridge.rs:121`, look up `self.calls.get_mut(name)` before allocating a key `String`. In `crates/viewer_hud/src/apply.rs:94-224`, skip string formatting for hidden fallback HUD panel groups.
4. In `MiniTiles::find` at `crates/swtor_world/src/minimap.rs:102-135`, break the inner `z` loop early once past empty rows and reuse one scratch `String`.
5. In `SoundBanks::load` at `crates/swtor_world/src/sfx.rs:195-272`, reuse `tor_vfs::Install` instead of re-mapping `.tor` archives cold, and parallelize the media-bank header scan.
6. In `movie::picture_into` at `crates/movie/src/lib.rs:163-171`, reuse a JPEG decode scratch buffer and write RGBA directly into `dst`.
7. In `MusicPlayer::cache` at `crates/viewer_music/src/lib.rs:142-181`, replace `cache.clear()` with single-entry FIFO eviction via `VecDeque<u32>`.
8. In `crates/flash_hud/src/backends.rs:77-98`, dispatch `wl-copy` on a background thread and bound `wl-paste` with a short timeout.
9. In `ConsolePlugin` at `crates/console/src/lib.rs:212-254` and `crates/console/src/vitals.rs:112-199`, gate `wgpu::Instance::generate_report()` and per-frame pipeline/entity scans on an active dump or diagnostic flag so automated benchmarks and console runs do not suffer periodic render-thread stalls.

### Bodies, Physics, and FX Micro-Churn

1. In `attach_drivers` at `crates/viewer_bodies/src/lib.rs:5678-5754`, insert a `NoDriver` marker component on skipped non-driver entities and filter `Without<NoDriver>`.
2. In `finish_local_pose_into` at `crates/viewer_bodies/src/lib.rs:5649-5676`, pass `needs_world: !body.cloth.is_empty()` and skip building and copying `scratch.world` when a character has no cloth.
3. In `Driven::movement_set` at `crates/viewer_bodies/src/driven.rs:2289-2427`, move the `(folder, Stance) -> Option<Arc<AnimationSet>>` cache into `ClipBank` so NPCs share stance sets.
4. In `HologramPlugin::apply_hologram_mode` at `crates/viewer/src/hologram.rs:288-355`, mark settled actors with a `HologramApplied` component and skip them unless `Added<Mesh3d>` occurs.
5. Guard unconditional per-frame `Visibility`, light, and material writes in `crates/viewer_fx/src/fx/step.rs:47`, `crates/viewer_fx/src/fx/materials.rs:1278-1435`, and `crates/viewer_combat/src/target_ring.rs:148-240`.
6. In `Ragdoll::World::step` at `crates/physics/src/ragdoll/world.rs:718-778`, early-return and reset `self.behind = 0.0` when no ragdoll is awake.
7. In `ClothSim::update` at `crates/physics/src/cloth.rs:582-593`, precompute a deduplicated `active_bones: Vec<usize>` list on construction and lerp only those bones.
8. In `ai::suspicion` at `crates/sim/src/ai.rs:1287-1298`, track `has_stealthed` during `AggroGrid::rebuild`, skip `suspicion` when false, and query `AggroGrid` when true.
9. In `crates/viewer_bodies/src/lib.rs:6036` and `crates/viewer_bodies/src/driven.rs:2122-2177`, call `set_body_weapon` only on driver creation or weapon change, and update `prev_slot` in-place via `clone_from`.

---

## Phase 5 Low-Cost Graphics Improvements

Every improvement below reuses data, prepasses, or shaders that OpenHero already computes or parses, adding significant visual fidelity for negligible GPU and CPU cost.

### Terrain Material and Filtering Upgrades

1. **Per-layer terrain normal mapping and gloss specular** in `crates/viewer_area/src/area_stream.rs:1431-1495`, `crates/viewer/src/terrain_splat.rs:34-48`, and `crates/viewer/src/terrain_splat.wgsl:148-209`. Pack the already-parsed `RotationMap1` and `GlossMap` layers into BC5/BC3 and BC1/BC3 `D2Array` textures, and sample them only for layers with `weight > 0.05` within 100 m of the camera using the already-uploaded `ATTRIBUTE_TANGENT`. Paired with Phase 2's BC compression, net terrain VRAM still decreases.
2. **Height-biased splat transitions and macro variation** in `crates/viewer/src/terrain_splat.wgsl:154-174`. Use each layer's diffuse luma as a micro-height bias on splat weights so rock and cobblestone edges break cleanly through grass and sand, and add subtle procedural world-XZ variation past 40 m to break up ground tiling.
3. **Normal-map mip renormalization and bilinear resampling** in `crates/viewer_area/src/area_stream.rs:1211-1219` and `crates/viewer_area/src/area_stream.rs:1502-1514`. Use `viewer::mips::chain_normal` (or native BC5/BC3 mips) for unpacked normal maps and replace nearest-neighbor resampling in `resample_layer` with bilinear/box filtering.
4. **Raise terrain anisotropy request to 16x** in `crates/viewer_area/src/area_stream.rs:1239` and `crates/viewer/src/terrain_splat.rs:181`. Change `capped_anisotropy(8)` to `capped_anisotropy(16)` so ground textures stay crisp at shallow grazing angles while still honoring lower user settings.

### Bloom, Tonemapping, and Anti-Aliasing Polish

1. **Use SWTOR's per-material alpha bloom mask** in `crates/viewer/src/swtor_bloom.wgsl:39-64`. World and character shaders already write SWTOR's bloom mask to render-target alpha (`oC0.w`). Weighting LDR `spec_bloom` by `src.a` while preserving `hdr_excess` stops bright matte walls and snow from blooming while making authored metallic specular and emissive trim bloom accurately at zero extra fetches.
2. **Drive skydome bloom from parsed room data** in `crates/viewer/src/skydome.rs:34-40` and `crates/viewer_lighting/src/lib.rs:1164-1168`. Sync `SkydomeMaterialExt` threshold and scale from each room's `sky_bloom_cutoff` and `sky_bloom_intensity` on room change instead of hardcoded `0.65 / 0.85`.
3. **Add 1-LSB IGN dithering** at the end of `fs_composite` in `crates/viewer/src/swtor_bloom.wgsl:140-185`. Adding `(ign(in.position.xy) - 0.5) / 255.0` in sRGB space removes 8-bit banding in dark space and indoor gradients for three instructions.
4. **Apply specular AA to glass and local lights** in `crates/viewer/src/glass.wgsl:117-120` and `crates/viewer/src/swtor_char_lighting.wgsl:1357-1680`. Passing `swtor_specular_aa_max_power(N)` removes indoor specular firefly shimmer on metallic armor, floors, and glass.
5. **Consistent world-space PCF shadow radius and Low-tier cascade blend** in `crates/viewer/src/swtor_lighting.wgsl:441-557` and `crates/viewer/src/swtor_char_lighting.wgsl:669-780`. Scale filter radius by `(dims.x / 1024.0).clamp(1.0, 1.5)` so High-tier 2048x2048 shadows do not appear harder than Medium, and enable the 1-tap overlap blend at cascade 0 to 1 on Low to remove the visible shadow seam at 6 to 10 m.

### Depth-Prepass Soft Particles, Water, and Grass

`DepthPrepass` is already active on Medium/High shadow quality and DLSS (`crates/openhero/src/scene_setup.rs:193-205`), so these effects reuse the existing depth buffer with no extra geometry pass.

1. **Soft VFX and volumetric fog edges** in `crates/viewer/src/animated_vfx.wgsl`, `crates/viewer/src/animated_uv.wgsl`, and `crates/viewer/src/animated_flipbook.wgsl`. Under `#ifdef DEPTH_PREPASS`, fade alpha-blended and additive VFX smoothly where they intersect floors and walls.
2. **Soft water shorelines and water local-light specular** in `crates/viewer/src/water.wgsl:164-235`. Feather shallow water edges over the first ~0.25 m via `prepass_depth` and evaluate nearby `SWTOR_LIGHT_FLAG_DO_WATER` lamps for indoor pool and fountain reflections.
3. **Grass wind sway** in `crates/viewer_area/src/grass.rs:395-410` and `crates/viewer/src/vegetation_vertex.wgsl:97-113`. Emit `ATTRIBUTE_SWAY` (`0.0` at roots, `1.0` at tips) in `grass::blade_mesh` to reuse the existing vegetation sway shader at zero extra draw calls.

### Character and Crowd Polish

1. **Wire SWTOR `CharacterShader` onto prepared NPC weapons** in `crates/viewer_bodies/src/lib.rs:3148-3184`. Pass the `.mat`-resolved `CharacterShader` instead of `shader: None` so NPC weapons get proper gloss, reflection, and rim lighting at zero extra draw calls.
2. **Quantized idle phase buckets for NPC crowds** in `crates/viewer_bodies/src/lib.rs:6391-6398`. Add a deterministic 8-bucket phase offset (`(entity.index() % 8) as f32 * 0.125`) so ambient NPCs stop swaying in lockstep while keeping shared pose cache reuse high.
3. **Shadow-caster distance hysteresis** in `crates/viewer_bodies/src/lib.rs:5880-5900`. Replace the hard 55 m toggle with a 52 m / 58 m hysteresis band to stop shadow popping and `NotShadowCaster` archetype churn.
4. **Gameplay head look-at** in `crates/viewer_bodies/src/lib.rs:5982-6004`. Reuse the existing zero-allocation `head_look_transforms_compiled` path for subtle head tracking toward the player's target during idle and locomotion.

### HUD and 3D Preview Crispness

1. **Premultiplied UI compositing** in `crates/flash_hud/src/gpu_blit.rs:108-347`. Composite Ruffle's premultiplied `Rgba8UnormSrgb` output directly with premultiplied blending (`One`, `OneMinusSrcAlpha`). That removes an entire full-screen un-premultiply render pass every HUD frame and preserves true additive glow lines without dimming the 3D scene behind them.
2. **Native HiDPI vector rendering for Flash HUD and nameplates** in `crates/flash_hud/src/lib.rs:488`, `crates/flash_hud/src/nameplates.rs:235`, `crates/flash_hud/src/space_overlay.rs:215`, and `crates/flash_hud/src/quad.rs:245`. Pass the window's physical pixel dimensions and actual DPI `scale_factor` instead of hardcoding `1.0` so Ruffle tessellates vector text and shapes at native resolution.
3. **Bilinear filtering for 3D character previews and Scaleform atlas crops** in `crates/flash_hud/src/live_image.rs:43-50` and `crates/flash_hud/src/convert.rs:195-210`. Replace `textureLoad` in `LiveBlitter` with `textureSample` using a linear sampler, and use bilinear interpolation in `convert::crop` when scaling mismatched Scaleform atlas cuts.

---

## Optional Tradeoff Items Excluded from Lossless Scope

The verifier flagged two items that save additional GPU time but carry a small visual tradeoff on specific scenes. Leave them out unless explicitly requested as configurable options.

1. **Capping High-tier `PointLightShadowMap` from 2048 to 1024** (`crates/openhero/src/scene_setup.rs:161-165`). This cuts spot-shadow fill cost by 4x on High, with sub-centimeter texels for normal indoor lamps, but very wide outdoor spot cones could appear slightly softer.
2. **Distant grass card LOD** (`crates/viewer_area/src/grass.rs:355-426`). Dropping distant grass chunks past 50% of `reach` from three crossed cards to one or two reduces alpha-test overdraw, but slightly thins distant grass density.

---

## Verification and Rollout Strategy

Before making any code edits, confirm whether a new git worktree on a dedicated branch (with a copied `target-box/release` directory) is desired and implement one focused commit per work package so every change is easy to benchmark and roll back.

1. **Build and unit tests.** Build incrementally with `scripts/viewer-quick.sh` inside `kjk-dev` (never changing Bevy features, `RUSTFLAGS`, or linker). Run targeted crate tests (`cargo test -p <crate>`) after each package, including new unit tests for `BC2`/`BC4`/`BC7` DDS headers, the O(1) LUT BC5 encoder bit-identity check, `posed_once` culling above 256 bodies, and per-unit aura index parity.
2. **Baseline and per-phase frame profiling.** Capture frame time (mean and 99th percentile), render-thread time, draw call count, and VRAM usage in three representative scenes before and after each phase: a densely populated hub with 256+ NPCs and 100+ local lights, an outdoor terrain planet with grass and water, and an active multi-target combat encounter with VFX and nameplates.
3. **Visual regression checks.** After Phase 1, Phase 2, and Phase 5, verify the visual output directly in OpenHero or via captured screenshots.
