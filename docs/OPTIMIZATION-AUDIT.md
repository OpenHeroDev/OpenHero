---
schema_version: 1
document_type: optimization_audit
repository: .
branch: main
commit: 0897fcd (main; base audit a0816938 + combat VFX merge 4d55841..9719b92 + Phase 0 8bd4900 + PRs #1, #2, #4, #5 + 061c87e + 0897fcd)
commit_date: "2026-12-14"
audit_date: "2026-12-05"
progress_updated: "2026-12-14"
total_crates_audited: 22
total_source_lines: 163795
build_constraints:
  - "Build viewer inside kjk-dev distrobox with scripts/viewer-quick.sh (CARGO_TARGET_DIR=target-box)."
  - "Never cold-build Bevy or external crates; seed new worktrees with cp -a ../OpenHero/target-box/release target-box/."
  - "Never run cargo clean on a build folder."
  - "Never set target-cpu=native, x86-64-v3, or AVX2 flags (AVX2 crashes Freebuff on this machine)."
  - "Cap compilation to 9 threads (75% of 12 logical threads; ~/.cargo/config.toml sets jobs = 9)."
  - "New viewer plugin crates require a --config profile.release.package.<crate>.incremental=true line in scripts/viewer-quick.sh."
  - "Run viewer tests with -p openhero or -p viewer_<name>, not -p viewer alone."
  - "Ask the user before creating a new git worktree; only merge worktree branches into main when asked."
---

# OpenHero Full Codebase Optimization Audit

> This is a record of 2026-12-05 with progress up to 2026-12-14, not the current state. Items marked done were done by then. An item without a mark may have been done since. Source paths were updated after crates were split. Line numbers are from the review date. See [OPTIMIZATION-PLAN.md](OPTIMIZATION-PLAN.md) for the later plan and [STATUS.md](STATUS.md) for the project today.

This document records a complete, crate-by-crate performance and architecture audit of all 22 crates originally audited on `main` at commit `a081693824a84524294dcff57d3929b53d392a3b` (updated for combat VFX at `75e3d07` and progress-tracked through `7981b30`). Every finding includes exact file paths, line ranges, symbol names, root causes, concrete impact, target designs, and verification criteria so another agent can execute any remaining item without re-auditing the repository.

### Progress Snapshot (`75e3d07..HEAD`)

| Status | Items | Commits / Notes |
| :--- | :--- | :--- |
| **Done** | `OPT-01`..`OPT-12`, `OPT-16`, `OPT-17`, `OPT-18`, `OPT-19`, `OPT-20`, `OPT-26`, `OPT-28`, `OPT-29`, `OPT-30`, `OPT-32`, `OPT-33`, `OPT-34`, `OPT-35`, `OPT-36`, `OPT-38`, `OPT-39`..`OPT-45`, `RW-01`..`RW-10` | `8bd4900` (Phase 0), `e2120a4` (`RW-03`), `ea43d7d` (`RW-01`/`RW-02`/`RW-04`), `57ae111` (Phases 2–3), `fe5aa83` (targeted optimization pass), `061c87e` (remaining `OPT-32`, `OPT-33`, `RW-01`, `RW-02`, and `RW-07` items), and `0897fcd` (worker NPC skinning and cloth binding, CSR occlusion, and Flash panel sync), plus `OPT-17` (creator single-parse + option cache), `OPT-36` (`looktool` UI virtualization, shared `Arc<Install>`/`Arc<Index>`, cached colour XMLs & GL uniforms, compacted submesh vertices, zero-copy `Texture = Decoded`, background bucket walk), and `RW-08` (`openhero/src/main.rs` split from 11,368 lines to 604 lines across 8 submodules) |
| **Partial** | `OPT-13`, `OPT-14`, `OPT-15`, `OPT-21`..`OPT-25`, `OPT-27`, `OPT-31`, `OPT-37`, `OPT-46`, `OPT-47` | Hot-path fixes landed across `swtor_world`, `fmt_swtor`, `swtor_prep`, `viewer_bodies`, and `cli`; remaining sub-items are lower-priority refactors (`Placed::model` `Arc`, `gr2::Vertex` layout split, `.acb`/WEM off-thread decode in `OPT-05`) |
| **Extra Perf Wins (Outside Audit)** | `sync_character_texture_options` `Assets::iter_mut` fix; SpeedTree `_l0/_l1/_l2` `VisibilityRange` LODs; apparent-size prop ranking & `Prop Detail`; memoized `decoded_key`/`gpu_texture_key` and worker `.gr2`/`.clo` prefetch; worker `PreparedNpcGeometry`, CSR `SupportGraph` and incremental `occlude` state, and `flash::sync_panels` gating/off-thread Codex | `4e75c03` (render thread `17.8 -> 8.8 ms`), `9165b11`, `02fdaa6`, `66772d3`, `061c87e`, `0897fcd` |
| **Open** | *(None)* | All standalone open items (`OPT-17`, `OPT-36`) and all `RW-01`..`RW-10` rewrites are complete |

---

## 1. Complete Crate Inventory

| Crate | Lines | Files | Verdict | Rewrite IDs | Targeted Opt IDs |
| :--- | ---: | ---: | :--- | :--- | :--- |
| `crates/swtor_world` | 40,360 | 63 | `rewrite` (5 modules) + `targeted` | `RW-01`, `RW-04`, `RW-05`, `RW-06` | `OPT-04`, `OPT-10`..`OPT-21`, `OPT-47` |
| `crates/fmt_swtor` | 29,885 | 51 | `rewrite` (4 modules) + `targeted` | `RW-01`, `RW-05`, `RW-06` | `OPT-22`..`OPT-27`, `OPT-46` |
| `crates/openhero` | 15,722 | 8 | `rewrite` (`main.rs` split/streaming) + `targeted` | `RW-03`, `RW-08` | `OPT-01`, `OPT-02`, `OPT-03`, `OPT-06`..`OPT-08`, `OPT-39`, `OPT-40`, `OPT-45` |
| `crates/cli` | 13,907 | 26 | `targeted` (offline tooling) | — | `OPT-37` |
| `crates/viewer_bodies` | 13,200 | 6 | `rewrite` (`fx.rs` + posing/joints) + `targeted` | `RW-02`, `RW-07` | `OPT-31`, `OPT-39`, `OPT-41`..`OPT-44` |
| `crates/viewer` | 8,745 | 38 | `rewrite` (DDS/material pipeline) + `targeted` | `RW-01`, `RW-07` | `OPT-28`, `OPT-29`, `OPT-30` |
| `crates/looktool` | 5,912 | 19 | `targeted` (standalone tool) | — | `OPT-36` |
| `crates/flash_hud` | 5,760 | 11 | `rewrite` (render transport) + `targeted` | `RW-03` | `OPT-09` |
| `crates/tor_vfs` | 4,950 | 9 | `rewrite` (index/cache layer) + `targeted` | `RW-10` | `OPT-22` |
| `crates/swtor_prep` | 4,798 | 8 | `targeted` | — | `OPT-27` |
| `crates/physics` | 4,416 | 9 | `targeted` | — | `OPT-33` |
| `crates/sim` | 3,717 | 8 | `targeted` (storage + AI rework for large areas) | — | `OPT-32` |
| `crates/viewer_hud` | 3,068 | 2 | `targeted` (rewrite `apply()`, retire dup combat HUD) | — | `OPT-03` |
| `crates/input` | 2,493 | 3 | `targeted` | — | `OPT-34` |
| `crates/console` | 1,949 | 5 | `solid` (minor benchmark-mode tweaks) | — | `OPT-38` |
| `crates/viewer_lighting` | 1,456 | 1 | `solid` (minor per-frame guards) | — | `OPT-30` |
| `crates/play` | 1,410 | 8 | `solid` | — | — |
| `crates/viewer_talk` | 1,324 | 1 | `targeted` | — | `OPT-05` |
| `crates/tuning` | 666 | 2 | `solid` | — | — |
| `crates/store` | 517 | 1 | `targeted` | — | `OPT-35` |
| `crates/movie` | 432 | 2 | `rewrite` | `RW-09` | — |
| `crates/viewer_music` | 320 | 2 | `targeted` | — | `OPT-05` |

---

## 2. Cross-Check Against `docs/LOADING-OPTIMIZATION.md`

Every item from `docs/LOADING-OPTIMIZATION.md` (3–4 December 2026) was re-verified on `main` (`a0816938`) and updated for progress through `7981b30`:

| Prior Audit Item | Status on `main` (`7981b30`) | Current Reference |
| :--- | :--- | :--- |
| Repeated `tor_vfs::Install::open` calls | **FIXED (`8bd4900`)** (shared `Install`/`Catalog` reused across startup/area/map/talk; `viewer_talk` only falls back if absent) | `OPT-05`, `OPT-06` |
| `PrototypeCatalog::build` 812,754-entry sweep (1.85 s) | **MITIGATED (async), STILL OPEN** (moved to `CatalogBuild` worker in `b29029d`, but still sweeps 812k entries instead of `PINF`/`PBCK`) | `RW-05`, `OPT-15`, `OPT-19` |
| Full mip-0 DDS CPU decode + uncompressed RGBA8 upload | **PARTIALLY ADDRESSED (`5c65814`, `b29029d`)** (CPU mip chains + sRGB LUTs + row-parallel skin/face added, but still CPU-decoded RGBA8) | `RW-01` |
| Ability sounds 1.3 s single-threaded + `.bnk` re-decompression | **PARTIALLY FIXED (`8bd4900`, `b29029d`)** (parallel logic banks + 16-bank media LRU + post-load worker; `wwise.rs` codebook cache still open) | `OPT-04` (done), `OPT-26` (open) |
| Spawner walk (1.26 s) + NPC looks (2.12 s) | **MITIGATED (async), STILL OPEN** (`SpawnerWalk`/`LookPrefetch` on workers in `b29029d`, but `appearance.rs` XML caching & `catalog.rs` record cache still open) | `RW-05`, `RW-06` |
| Duplicate area/room `.dat` parsing | **PARTIALLY FIXED** (`ParsedArea` exists, but `cutscene.rs`, `lighting.rs`, `lights.rs`, `placeables.rs` still re-parse) | `OPT-13`, `OPT-14` |
| Synchronous main-thread streaming (`occlude`, `stream_area_npcs`) | **LARGELY FIXED (`3354a1b`, `a9016af`, `d62fb83`)** (prop materials, NPC looks/faces/weapons/images/body types moved to workers; `main.rs` split & `flash_feed` remain) | `RW-08` |
| Instanced two-level collision (`f6b5c3f`) | **BUG FIXED (`8bd4900`), HOTSPOT STILL OPEN** (`find_path` now checks `self.instances`; per-frame Mutex/Vec storm & 1,024-entry `cache.clear()` cliff remain) | `RW-04` |
| Terrain LOD, `NoAutoAabb`, chunk streaming, portal lighting (`0767bbd`) | **PRESENT AND WORKING** (plus SpeedTree `_l0/_l1/_l2` `VisibilityRange` in `9165b11`; minor guards still needed in `viewer_lighting`) | `OPT-30` |

---

## 3. Dependency Graph and Recommended Execution Order

```mermaid
flowchart TD
    Q["Quick Wins: OPT-01, OPT-02, OPT-03, OPT-04, OPT-05, OPT-06"] --> R1["RW-01: DDS & Material Pipeline"]
    Q --> R2["RW-02: Instanced FX Engine"]
    Q --> R4["RW-04: Two-Level BVH Collision"]
    R10["RW-10: tor_vfs Index & Cache"] --> R5["RW-05: PINF/PBCK Catalog & GOM Cursor"]
    R5 --> R6["RW-06: Streaming XML & AppearanceCache"]
    R6 --> R7["RW-07: CompiledSkeleton & Pose Buffers"]
    R1 --> R8["RW-08: Split main.rs & Async Streaming"]
    R2 --> R8
    R7 --> R8
    R3["RW-03: Flash HUD Render Transport"]
    R9["RW-09: Streaming Movie Playback"]
```

- **Phase 0 (Immediate, high ROI, low risk) — MOSTLY DONE (`8bd4900`):** `OPT-01`, `OPT-02`, `OPT-03`, `OPT-04` (`sfx.rs`), `OPT-06`, `OPT-39`–`OPT-45`, and the `RW-04` `find_path` bug fix are complete. Remaining from Phase 0: `OPT-26` (`wwise.rs` codebook cache) and the off-thread WEM decode portion of `OPT-05`.
- **Phase 1 (Runtime FPS, VRAM, and hitch elimination):** `RW-04` (BVH collision), `RW-01` (GPU-compressed DDS + material pipeline; CPU mips & skin LUTs already landed), `RW-02` (instanced FX), `RW-03` (Flash HUD GPU sharing or native UI).
- **Phase 2 (Startup and area-load speed):** `RW-10` (`tor_vfs` index/cache), `RW-05` (`PINF`/`PBCK` catalog + GOM cursor), `RW-06` (streaming XML + `AppearanceCache`).
- **Phase 3 (Scalability, compile times, and cinematics):** `RW-07` (`CompiledSkeleton` + pose buffers), `RW-08` (split `main.rs` + `flash_feed` cleanup; async prop/NPC streaming already landed), `RW-09` (streaming movie decoder), plus remaining `OPT-*` items.

---

## 4. Full Rewrite Candidates (`RW-01` through `RW-10`)

### `RW-01` — GPU-Compressed Texture Upload and Material Pipeline

```yaml
id: RW-01
status: done
tier: rewrite_from_scratch
categories: [gpu, vram, ram, loading, architecture]
severity: critical
crates: [fmt_swtor, swtor_world, viewer, viewer_lighting]
files:
  - path: crates/fmt_swtor/src/dds.rs
    lines: [11-20, 93-100, 128-155, 165-192, 381-541, 556-604]
    symbols: [Decoded, MAX_SIDE, capped, halve, read_capped, metallic_roughness_from_gloss, emissive_from_mask, unpacked_normal, with_opacity, compressed]
  - path: crates/swtor_world/src/materials.rs
    lines: [88-300, 378-457, 488-491, 641, 778-783, 1035-1037, 1085, 1127, 1292-1311, 1463-1645]
    symbols: [to_linear, to_srgb, recolour_eye, tinted_skin, painted_face, bilinear, tinted_hair, Files::read, Library::textures, Library::capped_maps_dyed, Library::diffuse, Library::emissive_masked, Library::recoloured, Library::absorb, upscale_2x_deposterize]
  - path: crates/swtor_world/src/palette.rs
    lines: [174-182]
    symbols: [hue_pixel]
  - path: crates/viewer/src/dds.rs
    lines: [10-23]
    symbols: [image]
  - path: crates/viewer/src/materials.rs
    lines: [537-568, 613-637]
    symbols: [upscale_image_2x, into_image]
  - path: crates/viewer/src/garment.rs
    lines: [1-200]
    symbols: [GarmentMaterial, GarmentPlugin]
  - path: crates/viewer_lighting/src/lib.rs
    lines: [120-142]
    symbols: [cube_image]
subsumes: [OPT-28]
```

**Root causes:**
1. `fmt_swtor::dds` CPU-decompresses every BC1/DXT1 and BC3/DXT5 texture into uncompressed `RGBA8` (`Decoded { width, height, rgba: Vec<u8> }`) and reads only a single mip level, capping dimensions at `MAX_SIDE = 512` to survive CPU decode cost and memory blowup.
2. Every channel transform (`unpacked_normal` with per-pixel `sqrt()`, `metallic_roughness_from_gloss` two-pass float scan, `emissive_from_mask`, `with_opacity`) runs in scalar CPU loops and allocates a fresh `Vec<u8>`.
3. `viewer/src/dds.rs::image`, `viewer/src/materials.rs::into_image`, `viewer_lighting::cube_image`, and `fx::FxTextureCache` upload uncompressed `Rgba8UnormSrgb`/`Rgba8Unorm` with `mip_level_count = 1` and `RenderAssetUsages::default()` (`MAIN_WORLD | RENDER_WORLD`), causing 4x–8x VRAM usage, permanent duplicate CPU copies, and distant aliasing/shimmering.
4. `swtor_world::materials::Library::diffuse` (`1035-1037`) deep-clones the entire RGBA8 `Vec<u8>` into a second `Arc<Decoded>` whenever `opacity` is `None`, caching both `"raw:..."` and `"diffuse:..."` permanently.
5. `emissive_masked` (`1085`) and `recoloured` (`1127`) embed `Arc::as_ptr(diffuse) as usize` into string cache keys, breaking deduplication across worker-thread `Library` instances during `Library::absorb` (`1292-1311`) and double-counting `self.texels`.
6. `to_linear` and `to_srgb` (`88-106`) call `f32::powf(2.4)` / `powf(1.0/2.4)` per channel per pixel (`bilinear` at `378-405` calls `to_linear` 12 times per layer per pixel). `upscale_2x_deposterize` (`1463-1645`) runs single-threaded 5x5 xBRZ on CPU (~52 `sqrt`s per texel).
7. `Library::capped_maps_dyed` (`778-783`) formats a heap `String` using `Debug` (`{:?}`) on every cache hit.
8. Nine separate `ExtendedMaterial` plugins exist (`Skin`, `Hair`, `Eye`, `Garment`, `Vegetation`, `HmsTerrain`, `Saber`, `Hologram`, `SoftParticle`). Entities spawn as `StandardMaterial` and get swapped in `PostUpdate`, and `Upgraded*` caches never evict handles on area unload. `GarmentMaterial` exists only for an opt-in conversation CAS sharpen pass.

**Target architecture:**
1. Add `fmt_swtor::dds::DdsTexture` holding GPU format (`Bc1`, `Bc3`, `Bc5`, `Rgba8`), dimensions, mip count, face count, and raw compressed mip-chain bytes. Keep CPU decode only for software palette compositing and CLI probes.
2. Upload static `.dds` textures directly to Bevy as `TextureFormat::Bc1RgbaUnormSrgb` / `Bc3RgbaUnormSrgb` / `Bc5RgUnorm` with full mip chains and `RenderAssetUsages::RENDER_WORLD`.
3. Move SWTOR channel swizzling (DXT5nm normal unpack, opacity from `rotation.r`, emissive from `rotation.b`, gloss-to-roughness) into GPU shaders.
4. For CPU-composited character textures (until moved to GPU render-to-texture), replace `powf` with a 256-entry `to_linear` LUT and 4,096-entry `to_srgb` LUT, use typed cache keys (hash of path + dye params, never `Arc::as_ptr`), stop cloning opaque diffuses, generate mipmaps, and drop CPU buffers after GPU upload. Move 2x xBRZ upscaling to a GPU compute shader.
5. Collapse `GarmentMaterial` back into `StandardMaterial` and clear all `Upgraded*` caches on area teardown.

**Progress (`5c65814`, `b29029d`, `a9016af`, `061c87e`):**
- Replaced per-texel `powf` in `tinted_skin`/`painted_face` with 256-entry sRGB LUTs and row-parallel painting (`145 + 450 ms -> 12 + 24 ms` per 1024 head), parallelized/cached `scarred_normal`, and added CPU box-filter mipmap chains with alpha-coverage preservation and worker-side `materials::prebuild_images`.
- **Completed in `061c87e`:** Added `ForgetMaterials` and `upgrades::prune` cleanup to `UpgradedIce`, `UpgradedGlass`, `UpgradedFades`, and `UpgradedSkydomes`. Replaced `format!` `{:?}` cache keys in `swtor_world::materials` with typed `MatKey`/`TexKey`/`GpuTexKey` keys and removed duplicate unmasked diffuse `Arc` entries. Replaced `Arc::as_ptr` cache keys in `viewer::materials::Library` with `Weak`-memoized 64-bit content hashes (`decoded_key`/`gpu_texture_key`) while restoring `RenderAssetUsages::default()` when `track_upscale` is enabled. Added `GpuFormat::Bc1 | GpuFormat::Bc3` fast-path via `read_gpu` + `compressed_image` (`RENDER_WORLD`) in `viewer::dds::image`. Parallelized `upscale_2x_deposterize` via `std::thread::scope`, and updated `maps_of` to emit character emissives with `diffuse_linear` plus `age_map`, `wrinkle_map`, `wrinkle_mask`, and `vfx_layers`. (Collapsing `GarmentMaterial` into `UberMaterial` was skipped as superseded.)

**Acceptance criteria:**
- Area VRAM drops by >= 3.5x on Carrick Station and Tython.
- Static textures render with full mip chains and no 512px forced cap.
- `Library::textures` releases CPU pixel buffers after upload; `Library::absorb` deduplicates 100% of worker-decoded textures.

---

### `RW-02` — Instanced Combat and Particle FX Engine

```yaml
id: RW-02
status: done
tier: rewrite_from_scratch
categories: [gpu, cpu_frame, memory, compile_time]
severity: critical
crates: [viewer_bodies, openhero]
files:
  - path: crates/viewer_bodies/src/fx.rs
    lines: [234-446, 1255, 2022-2034, 2367-2777, 3950-4150, 4899-5031, 5305-5434, 5851-5865, 5995-6087, 6123-6363, 6430-6512]
    symbols: [FxTextureCache, find_attach, ActiveMover, step_fx_instances, spawn_emitter_node, build_lightning_mesh, spawn_lightning_node, step_fx, FxBeam, FxTrail]
  - path: crates/openhero/src/main.rs
    lines: [2131-2132]
    symbols: [ability_clips_and_fx]
```

**Root causes (updated for `4d55841..9719b92`, `fx.rs` now 6,514 lines):**
1. Every billboard particle spawns a separate Bevy `Entity`, clones 4+ heap-allocated `Curve` `Vec`s (`size`, `x_scale`, `y_scale`, `color`, plus `animated_tint`, `motion`, `alpha_test_ref`), and calls `materials.add(...)` or `soft_materials.add(...)` to allocate a unique material per particle (`3950-4150`, `6191-6363`). The combat VFX merge tripled the per-ability FX cap from 8 to 24 (`openhero/src/main.rs:2131-2132`), added `min_particles_per_meter` distance infill with max burst raised from 8 to 12 at 0.02–0.05 s intervals (`6123-6153`), and broadened `needs_soft_ext` (`4027-4031`, `6248-6251`) to include `blur_factor`, `normal_curvature`, `reflect`, and `gpu_mask_tex` — pushing far more particles onto `SoftParticleMaterial`.
2. Every frame, `step_fx` (`5851-5865`) updates each particle's `Transform` on CPU and calls `materials.get_mut` / `soft_materials.get_mut`, forcing per-particle PBR uniform buffer re-uploads and 1 draw call per particle.
3. `FxTrail` (`6430-6512`) allocates 5 fresh `Vec`s and replaces the entire `Mesh` asset every frame even when no sample was added or expired. `FxBeam` (`6025-6087`) with `eval_random_width_per_frame` clamps rebuilds to 30 Hz (`0.033 s`), reallocating 5 `Vec`s + `pts.clone()` (`4981`) and replacing the entire `Mesh`. Chained lightning (`5305-5434`) mutates the same shared material up to 4× per frame (`5995`), and `beam.linked_light` enqueues a world-locking `commands.queue` closure on every rebuild (`6046-6055`) just to set `Transform.translation`.
4. `FxTextureCache` (`234-446`) reads `.tor` archives, CPU-decodes `.dds` to mip-0 RGBA8 with permanent CPU copies, runs per-pixel CPU hue-ramp/vignette/mask loops, and parses `.gr2` + generates MikkTSpace tangents synchronously inside `PostUpdate` on first cast.
5. `step_fx_instances` (`2367-2777`) allocates a fresh `HashSet<String>` (`group_names`) every frame per active `FxInstance` even when `inst.events` is empty, and formats heap strings (`"grp:{i}"`, `"stop_grp:{i}"`, `"dum:{i}"`, `"mod:{i}"`, `"emt:{i}"`, etc.) across all 12 node lists to query `inst.fired: HashSet<String>` (plus 2 `to_ascii_lowercase()` allocations per model at `2459-2465`).
6. `ActiveMover` (`2022-2034`) calls `find_attach` (`1255`) every frame per moving projectile, linearly scanning all `bodies`, allocating `Vec<&str>`, and linearly scanning skeleton bones with `eq_ignore_ascii_case`.
7. Living inside `viewer_bodies` (6,514 of ~13,200 lines) slows incremental compiles for both FX and character work.

**Target architecture:**
1. Split into a dedicated `crates/viewer_fx` plugin crate (and add its incremental config line to `scripts/viewer-quick.sh`).
2. Store particles in flat SoA/struct pools grouped by `(texture_id, blend_mode, soft_depth)` and render via a single instanced billboard shader (1 draw call per batch; instance buffer carries pos, size, rotation, color, UV rect).
3. Render all trails and lightning beams from a single pre-allocated dynamic vertex/index buffer updated in place each frame.
4. Compile `ResolvedFx` node graphs once at load into integer-indexed arrays and `u64`/bitset fired masks (zero `HashSet<String>` or `format!` per frame; also fixes the `has_unfired_stop_or_timeout` key-mismatch bug).
5. Resolve attachment bone indices once when an `FxInstance` spawns; preload FX textures and meshes asynchronously on worker threads; evaluate hue ramps, masks, and vignettes in the shader.

**Progress (`061c87e`):**
- Converted `upload_ribbon`, `step_beam`, and `sync_stealth_and_interact_vfx` to mutate grow-only pre-allocated `Handle<Mesh>` buffers in place, and added `ModelMeshSlot::free_materials` pooling for `ParticleKind::Model`.
- Replaced `Arc::make_mut(&mut inst.spec)` with `FxInstanceOverrides` on `FxInstance`, added `Local<FxStepScratch>` in `step_fx_instances`, replaced `beam.linked_light` `commands.queue` updates with direct query updates, and added `"fx-prewarm"` background pre-warming plus BC1/BC3 `read_gpu` + `compressed_image` (`RENDER_WORLD`) fast path in `FxTextureCache`.

**Acceptance criteria:**
- 200+ simultaneous combat particles issue <= 10 draw calls and zero per-frame material/mesh allocations.
- Zero `HashSet<String>` or `format!` allocations in `step_fx_instances`.
- No synchronous `.tor` reads in `PostUpdate`.

---

### `RW-03` — Flash HUD Render Transport

```yaml
id: RW-03
tier: rewrite_from_scratch
categories: [gpu, cpu_frame, latency, vram]
severity: critical
crates: [flash_hud, openhero]
files:
  - path: crates/flash_hud/src/lib.rs
    lines: [1260-1276, 2013-2023]
    symbols: [FlashHud::new_with_fonts, FlashHud::render_into]
  - path: crates/flash_hud/src/thread.rs
    lines: [3-4, 477-505]
    symbols: [HudThread]
  - path: crates/openhero/src/flash/mod.rs
    lines: [2488-2533]
    symbols: [show]
```

**Root causes:**
1. `FlashHud::new_with_fonts` (`lib.rs:1260-1276`) creates a second independent `wgpu::Instance`, `Adapter`, `Device`, and `Queue` on the `flash hud` thread.
2. On every dirty Flash frame, `render_into` (`lib.rs:2013-2023`) calls `renderer.capture_frame_into(out, false)` — a synchronous GPU-to-CPU readback of the entire window framebuffer (8.3 MB at 1080p, 14.7 MB at 1440p, 33.2 MB at 4K), costing 15–45 ms at 1080p on top of ~20 ms of ActionScript VM execution.
3. `flash.rs::show` (`2488-2533`) replaces `image.data` in Bevy's `Assets<Image>`, forcing a full CPU-to-GPU upload back across PCIe into Bevy's wgpu device.

**Target architecture (choose one with user):**
- **Option A (Shared GPU render target):** Run Ruffle's `WgpuRenderBackend` directly against Bevy's `RenderDevice`/`RenderQueue` into a Bevy `Image` render target texture in the render world (or share a Vulkan external-memory/DMABUF texture between devices), eliminating the 8–33 MB GPU→CPU→GPU round-trip completely.
- **Option B (Native UI replacement):** Replace the Ruffle/AS2 runtime with native Bevy UI driven by SWTOR's extracted art assets and layouts, eliminating both the 20 ms ActionScript VM cost and the 15–45 ms readback cost.

**Acceptance criteria:**
- Zero full-frame GPU→CPU readbacks or CPU→GPU uploads for HUD compositing during gameplay.
- HUD latency drops below 1 frame.

---

### `RW-04` — Two-Level BVH World Collision and Pathfinding

```yaml
id: RW-04
status: done
tier: rewrite_from_scratch
categories: [cpu_frame, memory, bug]
severity: critical
crates: [swtor_world]
files:
  - path: crates/swtor_world/src/collision.rs
    lines: [338-365, 405-415, 440-497, 616-686, 694-974]
    symbols: [InstanceSolids::collect_near, terrain_height_at, near_box, instance_solids, Collision::step, Collision::camera, Collision::find_path, floor_under, push_out, blocked]
```

**Root causes:**
1. **Active regression bug in `find_path` (`704-706`):** `if self.solids.is_empty() { return Some(vec![goal]); }` short-circuits immediately on every area built via `from_placed_refs` (which populates `self.instances` and leaves `self.solids` empty), causing NPCs and pathfinding to ignore all walls.
2. **Per-frame heap allocation + Mutex storm:** `Collision::step` (`616-646`) calls `push_out` (up to 4 iterations) and `floor_under`, each calling `near_box` (`440-480`). `near_box` allocates `Vec<Solid>` and `Vec<u32>`, sorts/dedups instance IDs, locks `self.cached_instances` (`482-497`), and calls `InstanceSolids::collect_near` (`338-365`) which allocates another `Vec<u32>`, sorts/dedups, and copies 64-byte `Solid` structs by value. Every moving actor allocates 10–30 heap `Vec`s per frame.
3. **Cache-eviction frame spike (`492-494`):** `if cache.len() >= 1024 { cache.clear(); }` wipes all cached room grids in a single frame.
4. **O(T) terrain scan (`405-415`):** `terrain_height_at` linearly iterates every `HeightTile` on every `floor_under` and every `camera()` raymarch step.
5. **Slow XZ-only sphere marching (`651-686`, `970-974`):** `Collision::camera` marches up to ~65 fixed steps testing all XZ-overlapping triangles across all vertical floors.
6. **Pathfinding cost:** Even after fixing line 704, `find_path` runs 8 directions × 8 sub-steps × `self.step()` = 64 allocation-heavy `step()` calls per A* expansion (up to 64,000 `step()` calls synchronously).

**Target architecture:**
1. Build one immutable local-space BVH per unique model in `Collision::models` (built once in parallel during area load).
2. Build one immutable top-level world-space BVH over all `PlacedCollider` instances and `HeightTile` AABBs (plus a 2D grid index for `HeightTile` height lookups).
3. Perform `step`, `floor_under`, `push_out`, and `camera` by traversing the top-level BVH and transforming the query capsule/ray into each candidate instance's local space — zero `Mutex`, zero `InstanceSolids` expansion, zero per-query heap allocations, exact 3D vertical culling, and analytic ray/swept-sphere intersection for `camera()`.
4. Fix `find_path` to check `self.solids.is_empty() && self.instances.is_empty()` immediately, and back it with zero-alloc BVH queries.

**Progress (`8bd4900`, `ea43d7d`):**
- Fixed the `find_path` regression (`crates/swtor_world/src/collision.rs` checks `self.solids.is_empty() && self.instances.is_empty()`).
- Implemented the two-level immutable BVH (`Bvh` with fixed `[0u32; 64]` stack traversal in `visit_aabb`, `ModelBvh` reuse across placed instances in `from_placed_refs_skipping`, and `PlacedCollider` `instance_bvh` in `visit_solids_filtered`) and the 2D `HeightTile` spatial grid (`TERRAIN_CELL = 64.0`, `terrain_cells`, `terrain_height_at`).

**Acceptance criteria:**
- Zero heap allocations and zero mutex locks in `Collision::step` and `Collision::camera`.
- ~~`find_path` routes around walls on areas loaded via `from_placed_refs`.~~ *(Done in `8bd4900`.)*
- No cache-eviction frame spikes on large areas (Carrick Station, Tython).

---

### `RW-05` — `PINF`/`PBCK` Prototype Catalog and Zero-Copy GOM Field Cursor

```yaml
id: RW-05
tier: rewrite_from_scratch
categories: [loading, ram, compile_time]
severity: high
crates: [swtor_world, fmt_swtor]
files:
  - path: crates/swtor_world/src/catalog.rs
    lines: [46-53, 188-289, 402-487, 505-551]
    symbols: [PrototypeCatalog::build, objects_by_id, bucket_names, bucket_cache, records_starting_with, names_starting_with, names_ending_with, stage, objects]
  - path: crates/fmt_swtor/src/gom/mod.rs
    lines: [142-188]
    symbols: [Node::stream]
  - path: crates/fmt_swtor/src/gom/fields.rs
    lines: [262-291]
    symbols: [decode]
  - path: crates/fmt_swtor/src/gom/known.rs
    lines: [1-3227]
    symbols: [known]
  - path: crates/fmt_swtor/src/gom/pack.rs
    lines: [76]
    symbols: [objects]
subsumes: [OPT-19]
```

**Root causes:**
1. `PrototypeCatalog::build` (`catalog.rs:188-289`) sweeps all 812,754 archive entries via `install.sweep_order()` + `read_hash_prefix(hash, 4)` and decompresses/parses all 997 `PBUK` buckets single-threaded (~1.85 s on every launch), ignoring `PINF`/`PBCK` which `fmt_swtor::gom::pack` already parses.
2. `BucketRecord` (32 bytes) is duplicated in `objects_by_id` and `bucket_names`, with ~131k+ individual heap `String` keys.
3. `records_starting_with`, `names_starting_with`, `names_ending_with`, and `stage` (`402-519`) linearly scan all keys and allocate `name.to_ascii_lowercase()` for every key.
4. `bucket_cache` (`53`) is an unbounded `Mutex<HashMap<u64, Arc<[u8]>>>` that never evicts (ballooned permanently by `Missions::reindex`), while `records_starting_with` and `objects` bypass it and re-decompress buckets directly. No decoded-record cache exists.
5. `gom::Node::stream` (`156-188`) copies uncompressed bytes (`to_vec()`) instead of `Cow<[u8]>` and instantiates a fresh `ruzstd::StreamingDecoder` into an un-preallocated `Vec::new()` on every zstd bucket record.
6. `gom::fields::decode` (`262-291`) eagerly allocates a full heap AST (`Value::Str(String)`, `List(Vec<Value>)`, `Map(Vec<(Value, Value)>)`, `Object(Vec<Field>)`) even when callers only want 1–3 field IDs.
7. `gom/known.rs` is a 3,227-line monolith bundling 15+ unrelated decoders, hurting incremental compile times. `gom/pack.rs:76` parses 726,494 `PINF` records into `Vec::new()` without `with_capacity`.

**Target architecture:**
1. Build `PrototypeCatalog` directly from `PINF` and `PBCK` (using `Vec::with_capacity`), storing records in a dense `Vec<BucketRecord>` + single lowercase string arena + sorted index (so prefix queries are `O(log N)` binary search with zero allocations).
2. Replace `bucket_cache` with a bounded LRU cache (used by all read paths) plus a small LRU decoded-record cache.
3. Add a zero-copy `FieldCursor<'a>` in `fmt_swtor::gom::fields` that yields `(field_id, raw_slice)` and skips unwanted fields in-place (`skip_value()`), backed by a reusable decompression buffer and native `zstd` instead of pure-Rust `ruzstd`.
4. Split `fmt_swtor/src/gom/known.rs` into focused submodules (`abilities.rs`, `effects.rs`, `stats.rs`, `npcs.rs`, `items.rs`, `classes.rs`).

**Acceptance criteria:**
- `PrototypeCatalog` construction drops from ~1,850 ms to < 150 ms.
- `bucket_cache` memory stays bounded during full mission indexing.
- Prefix queries do zero heap allocations.

---

### `RW-06` — Streaming XML Pull-Parser, Shared `AppearanceCache`, and Cached FX Resolution

```yaml
id: RW-06
tier: rewrite_from_scratch
categories: [loading, cpu_frame, ram]
severity: high
crates: [fmt_swtor, swtor_world]
files:
  - path: crates/fmt_swtor/src/mat.rs
    lines: [46-280]
    symbols: [read_xml, Element, decode_entities]
  - path: crates/fmt_swtor/src/fxspec.rs
    lines: [17-32, 185-195, 437-463, 1034-1901]
    symbols: [decode_utf16_or_utf8, Curve::constant, split_curve_tokens, field_map, read_fxspec_xml]
  - path: crates/fmt_swtor/src/appearance.rs
    lines: [718-876, 972, 1032-1120]
    symbols: [part_from, Index::read, Index::entry, Index::attachment, Index::mesh, Index::material, Index::overrides, read_dye_palette, collect, attachment_only]
  - path: crates/fmt_swtor/src/aam.rs
    lines: [156-172, 216-218]
    symbols: [ActionTable::find]
  - path: crates/swtor_world/src/appearance.rs
    lines: [289, 301, 455-565, 605-645, 705-800]
    symbols: [weapon_mesh_from_item, slot_index, outfit_for_appearance, colour_table, skin_colour, garment_dyes, colour_dye, face_layer, face_layers, npp_record, npp_by_id]
  - path: crates/swtor_combat_data/src/fx.rs
    lines: [1217-1240, 1468-1481, 1785-1856, 1916-1936, 1938-3775]
    symbols: [resolve_recursive, resolve, model_materials_info, find_nested_fxspec, resolve_xml]
  - path: crates/swtor_world/src/sfx.rs
    lines: [330-358]
    symbols: [fxspec_sounds]
```

**Root causes (updated for `4d55841..9719b92`):**
1. `mat::read_xml` (`46-280`) is a hand-rolled DOM parser allocating `Element { name: String, text: String, attributes: Vec<(String, String)>, children: Vec<Element> }` for every node and a new `String` in `decode_entities` for every text/attribute slice. Twelve modules funnel through it, including multi-MB `art/dynamic/<slot>/index.xml` files, the 6,600-action `.aam` XML, and every `.fxspec` file.
2. `fxspec::read_fxspec_xml` (`fxspec.rs:1051-1901`) double-allocates UTF-16LE input (`Vec<u16>` then `String`), builds the full `mat::read_xml` DOM, builds a fresh `BTreeMap<&str, &str>` (`field_map`) for every single `<e>` element across all 12 `_fx*List` loops, and allocates raw `String`s for enum keywords (`"ONFXSTART"`, `"LINEAR"`, `"CASTER"`) immediately re-parsed in `swtor_world::fx`.
3. `swtor_world::fx` (`3,965` lines; `resolve_xml` alone is `1,838` lines at `1938-3775`) has **zero caching** for `.fxspec`, `.prt`, `.gr2`, `.mat`, or `.dds` reads. On every emitter, `find_nested_fxspec` (`2192`) walks `.EmitSpec` up to 4 levels deep; when it returns `None`, lines `2233-2242` deep-clone `emitter_prt` and immediately re-read and re-parse the exact same `.EmitSpec` `.prt` chain a second time. `model_materials_info` (`1785-1856`) runs full `gr2::read` just to inspect `model.materials`. For every `FxLight` with `ramp_map`/`illum_map`/`falloff_map` (`3405-3432`), it synchronously reads and fully CPU-decompresses `.dds` via `dds::read` just to average luminance into one float.
4. **Regression in `swtor_world::sfx::fxspec_sounds` (`330-358`):** Changed from a lightweight `<e>` scan to calling full `fmt_swtor::fxspec::read_fxspec_xml(&bytes)` and throwing away all 12 lists except `sounds`. Because `openhero/src/main.rs:2780` calls `sfx::effect_sounds` while `main.rs:1907` calls `fx::resolve`, every `.fxspec` is synchronously read and full-DOM-parsed at least twice.
5. `fmt_swtor::appearance::Index::read` walks the DOM tree 3 times and has 3 separate `O(N^2)` loops (`collect` walking ancestor subtrees, `attachment_only` linear dedup, `Index::read` linear dedup). All query methods (`entry`, `attachment`, `mesh`, `material`, `overrides`) are `O(N)` linear scans; `aam::ActionTable::find` linearly scans 6,600 actions and allocates `Vec<&Action>`.
6. `swtor_world::appearance` has **zero caching** of `index.xml`, `skincolor/index.xml`, `garmenthue/index.xml`, `complexion`, `facepaint`, or `age` XMLs — every single NPC re-reads and re-parses multi-MB XMLs from scratch.
7. `npp_by_id` (`785-800`) falls through to `catalog.fields_and_name_by_id` even on plain integer fields (like NPC level) and non-`npp.` objects, probing `tor_vfs` and decompressing unrelated GOM records only to discard them; on hits, it reads the bucket twice.
8. `weapon_mesh_from_item` (`289, 301`) calls `install.read(&path).is_some()` (full `.gr2` decompression) instead of `install.locate(&path).is_some()`.

**Target architecture:**
1. Replace `mat::read_xml` with a zero-alloc streaming pull-parser (`quick-xml` or borrowed-slice event tokenizer) and parse `fxspec` enum fields directly without `BTreeMap` intermediates.
2. Rewrite `fmt_swtor::appearance::Index` and `aam::ActionTable` to parse in a single streaming pass into `HashMap` / sorted `Vec` tables (`O(1)` / `O(log N)` lookups). Deduplicate `appearance::read_dye_palette` with `fmt_swtor::palette`.
3. Introduce `swtor_world::appearance::AppearanceCache` and `swtor_world::fx::FxResolveCache` (shared via `Arc` across worker threads) caching parsed slot indices, color tables, face layers, `.prt` chains, `.gr2` material headers, `.mat` info, `.dds` light LUT scalars, and single-pass `.fxspec` parses (feeding both visual FX and `sfx::fxspec_sounds`).
4. Restrict `npp_by_id` to `npp.`-prefixed IDs using `catalog.name_by_id` first (single bucket read) and replace `install.read().is_some()` with `install.locate().is_some()`.

**Acceptance criteria:**
- Each `index.xml` and color table is parsed at most once per process run.
- Zero `O(N^2)` loops in `Index::read`; `O(1)` slot/action lookups.
- Measurable reduction in `show_area` NPC look resolution time (currently 2.12 s on ship demo).

---

### `RW-07` — Compiled Skeleton, Zero-Alloc Posing, and ECS Joint Reduction

```yaml
id: RW-07
status: done
tier: rewrite_from_scratch
categories: [cpu_frame, memory, compile_time]
severity: high
crates: [viewer_bodies, viewer]
files:
  - path: crates/viewer_bodies/src/lib.rs
    lines: [230, 261, 449, 786, 808-839, 2767-2868, 3020-3536]
    symbols: [PieceMesh, OutfitPiece, attach_outfit, aim_transforms, head_look_transforms, animate_skinned_bodies]
  - path: crates/viewer_bodies/src/driven.rs
    lines: [122-129, 903-940, 989-1026]
    symbols: [ClipBank::clip, Driven::step, Driven::apply]
  - path: crates/viewer/src/blend.rs
    lines: [69-83, 465-493]
    symbols: [BoneMask::resolve, rotate_chain]
  - path: crates/viewer/src/model.rs
    lines: [76-103, 248-377, 493-566]
    symbols: [submeshes, skinned_with, pose_world, apply_face_local, pose_world_with_face, posed_from_world]
```

**Root causes:**
1. `attach_outfit` (`lib.rs:808-839`) spawns 140–180+ Bevy ECS entities per character (one per bone + cloth particle), totaling 7,000–18,000 joint entities in hubs, written one by one via `transforms.get_mut(*joint)` (`3505-3509`) and propagated by Bevy every frame.
2. `model::skinned_with` (`248-352`) retains full CPU `Skin` arrays (`bones`, `weights`, `rest`, `normals`, `inverse_bind`) in every `PieceMesh` and `OutfitPiece` even though `posed_from_world` is test-only and runtime skinning is GPU-only.
3. `skinned_with` (`296-314`) runs an `O(V_unweighted × V_weighted)` brute-force nearest-vertex search for hair/cloth vertices, and both `skinned_with` (`335-351`) and `submeshes` (`76-103`) duplicate the entire vertex buffer and re-run MikkTSpace `generate_tangents()` for every submesh.
4. `Driven::step` (`903-926`) clones `base.folder` and `base.skeleton` and allocates `Vec<String>` + `HashMap<String, Option<f32>>` (9 role names) every frame per body; `Driven::apply` (`989-1026`) clones `self.pose`, `set.folder`, `upper_mask`, and `local` every frame per body.
5. `aim_transforms`, `head_look_transforms`, and `blend::rotate_chain` do linear case-insensitive string scans over the skeleton and `is_descendant` parent-chain walks (`O(B^2)`) every frame. `apply_face_local`, `pose_world`, and `pose_world_with_face` build fresh `HashMap<&str, ...>` on every call. `animate_skinned_bodies` allocates `HashMap<Entity, Vec3>` and `Vec<PosedBody>` every frame and calls `std::env::var` repeatedly per body (`3020-3036`, `3209`, `3243`, `3287`, `3326`, `3428`).

**Target architecture:**
1. Precompute `CompiledSkeleton` once per rig: integer indices for `aim_chain`, `head_look_chain`, `upper_body_mask`, `fc_*` FaceFX bone map, and topological descendant ranges.
2. Evaluate poses into pre-allocated scratch buffers on each `Driven` / animation system (zero `HashMap`/`Vec`/`String` allocations per frame). Pre-cache role clip lengths per stance.
3. Remove runtime `Skin` CPU arrays (keep `is_skinned: bool`), compact vertex buffers per submesh in `model.rs`, and replace the `O(V^2)` nearest-vertex search with a spatial grid.
4. Prune non-deforming helper bones from ECS joint entities (and consider LOD/custom skinning buffers for distant NPCs). Cache env flags in `OnceLock`.

**Progress (`061c87e`, `0897fcd`):**
- Added `CompiledSkeleton` (`O(1)` lowercase ASCII bone lookup, Euler DFS `tin`/`tout` `is_descendant`, pre-resolved attachment indices, and `keep_joint_bones`), `PoseScratch` with zero-allocation `*_into` pose evaluation APIs, `skinned_gpu_with` / `has_skin: bool`, `fill_unweighted_nearest_spatial`, compacted per-submesh vertex buffers in `bevy_submesh`, and `helper_joint` ECS joint reduction in `attach_outfit`.
- Moved NPC outfit and weapon skinned-mesh building, MikkTSpace tangents, skinned bounds, and `ClothInstance` construction onto background worker threads (`PreparedNpcGeometry`), cached rest joint transforms and inverse bind poses per `AnimationSet`, and handled `hair`-slot `SkinB` attachments in `prepare_look_skins`.

**Acceptance criteria:**
- Zero per-frame heap allocations and zero `std::env::var` calls in `animate_skinned_bodies`, `Driven::step`, and `Driven::apply`.
- `>= 40%` reduction in ECS joint entities and memory per character.

---

### `RW-08` — Decompose `crates/openhero/src/main.rs` and Move Streaming Off Main Thread

```yaml
id: RW-08
status: done
tier: rewrite_from_scratch
categories: [compile_time, cpu_frame, loading, architecture]
severity: high
crates: [openhero]
files:
  - path: crates/openhero/src/main.rs
    lines: [290-388, 495-991, 1071-1870, 2690-5215, 5914-5934, 6169, 7119, 7924-8587]
    symbols: [Stage::Input, Stage::World, show_area, open_or_shared_install, occlude, stream_area_npcs, flash_feed, hud, build_hud]
```

**Root causes:**
1. `main.rs` is a 9,191-line monolith containing 12+ unrelated subsystems (including a 1,043-line `show_area`), forcing full typecheck/codegen of the entire file on any edit.
2. `occlude()` (`5004-5029`, 4 ms budget) and `stream_area_npcs()` (`5154-5209`, 6 ms budget) perform synchronous archive I/O and `.dds`/`.gr2` CPU decoding on the main thread (10+ ms/frame hitches while walking). `stream_area_npcs` also linearly scans `pending.pending` every frame without spatial partitioning or movement early-out.
3. `flash_feed()` (`7924-8279`) locks 4 global `Mutex`es per ability (48+ locks/frame) and clones/re-formats all ability descriptions (`~60+` `String`s/frame) just to diff `*feed != next`.
4. `Stage::Input` (7 systems) and `Stage::World` (5 systems) are overly `.chain()`ed, preventing Bevy parallel schedule execution of independent systems.

**Target architecture:**
1. Split `main.rs` into focused modules/plugin crates: `app_config` (single-parse env/CLI config + early `SharedInstall`), `area_stream` (background worker pool for prop/NPC mesh+texture decoding; main thread only inserts finished handles), `combat_bridge`, `hud_bridge` (cached per-loadout ability descriptions/icons + dirty-tracked feed), and `harness`.
2. Unchain independent systems in `Stage::Input` and `Stage::World`.

**Progress (`b29029d`, `3354a1b`, `a9016af`, `d62fb83`, `fe5aa83`, `061c87e`, `0897fcd`, plus final split):**
- Moved startup and streaming decode work off the main thread: `CatalogBuild`, `SpawnerWalk`, `LookPrefetch`, `prepare_clips`, `prepare_arm` (`ArmBuild`), post-load ability sounds, `occlude` prop material decoding (`prebuild_prop_images` and `decode_named_maps_with_images`), and NPC look/skin/weapon/image/body-type/`.gr2`/`.clo`/skinned-mesh/cloth preparation (`stream_area_npcs` with `PrefetchedGr2` and `PreparedNpcGeometry`).
- Replaced `occlude` full-graph rebuilds with a CSR `SupportGraph` and incremental ECS state tracking, and eliminated `flash::sync_panels` main-thread stalls via lowercase mission indexing, `map_markers` fingerprinting, batched answer updates, off-thread Codex tree building, and `Arc<Collections>` sharing.
- Unchained independent systems in `Stage::Input` and `Stage::World`, and added epoch-based ability metadata caching in `flash_feed`.
- Split `crates/openhero/src/main.rs` from 11,368 lines down to 604 lines of wiring across eight focused submodules (`config.rs`, `armory.rs`, `perf.rs`, `area_stream.rs`, `scene_setup.rs`, `combat_input.rs`, `hud_bridge.rs`, `harness.rs`).

**Acceptance criteria:**
- `main.rs` reduced to < 800 lines of wiring.
- ~~Zero synchronous `.tor` reads or `.dds`/`.gr2` decodes during `Update` walking frames.~~ *(Largely done via worker threads in PR #2/#5; verify remaining edge paths.)*
- Incremental build time for HUD/combat tweaks drops measurably.

---

### `RW-09` — Streaming Cutscene Video Decoder (`crates/movie`)

```yaml
id: RW-09
tier: rewrite_from_scratch
categories: [ram, cpu_frame]
severity: medium
crates: [movie]
files:
  - path: crates/movie/src/lib.rs
    lines: [49-57, 97-134, 164-169]
    symbols: [Movie::decode, Movie::picture]
  - path: crates/movie/src/ffmpeg.rs
    lines: [64-108]
    symbols: [Ffmpeg::transcode]
```

**Root causes:**
1. `Ffmpeg::transcode` (`64-108`) transcodes `.bik` into an entire in-memory MJPEG `Vec<u8>`, then copies it into a second `Vec<u8>` via `Movie::encode` (~1.6 GB peak RAM and ~800 MB disk for a 3-min 1080p intro).
2. `Movie::decode` (`97-134`) holds the entire movie in RAM (`Vec<u8>`).
3. `Movie::picture` (`164-169`) synchronously CPU-decodes JPEG and allocates a fresh ~8 MB RGBA8 `Vec<u8>` per frame (~240 MB/s allocation churn at 30 fps).

**Target architecture:**
- Stream directly from `ffmpeg` (or mmap'd chunked/H.264/VP9 stream) on a background decode thread into a 2–3 frame pre-allocated RGBA ring buffer.

**Acceptance criteria:**
- Movie playback RAM stays < 40 MB regardless of movie length; zero per-frame RGBA `Vec` allocations.

---

### `RW-10` — Compact `tor_vfs` Index and Cache Layer

```yaml
id: RW-10
tier: rewrite_from_scratch
categories: [ram, loading]
severity: medium
crates: [tor_vfs]
files:
  - path: crates/tor_vfs/src/lib.rs
    lines: [33-36, 278, 458, 472, 850-891]
    symbols: [Located, Install::index, Install::open, Install::read_hash_prefix]
  - path: crates/tor_vfs/src/cache.rs
    lines: [110-211, 273]
    symbols: [cache::parse, cache::load, Kinds]
  - path: crates/tor_vfs/src/overrides.rs
    lines: [196-200]
    symbols: [overrides::scan]
```

**Root causes:**
1. `Install::index` (`HashMap<u64, Located>`) and `Kinds::map` hash 800,000 already-uniform 64-bit `lookup3` hashes with SipHash-1-3.
2. `Located` is 48 bytes (`archive: usize` + 40-byte `myp::Entry` including a duplicate `hash: u64`), consuming ~60–80 MB RAM.
3. On cold cache miss, `cache::parse` mmaps all 102 `.tor` files, drops them, and `Install::open` mmaps all 102 `.tor` files a second time. On cache hit, `cache::load` reads ~35 MB into a `Vec<u8>`, deserializes 800k structs, and inserts all 800k into a SipHash `HashMap`.
4. `Install::open` eagerly loads `kinds-*.bin` (~32 MB+ RAM) even when no sweep runs; `read_hash_prefix` locks a `Mutex` and allocates a 4-byte `Vec<u8>` per hit.
5. `overrides::scan` (`196-200`) builds `by_base: HashMap<String, Vec<&str>>` over all 800,000 names *before* checking if `override_dir` contains any flat files (800k `String` allocations).

**Target architecture:**
- Pack `Located` to <= 28 bytes (`archive: u16`, drop duplicate `hash`), use identity/no-hash hasher (or mmap'd sorted flat table with binary/robin-hood lookup), keep `Mmap`s from cold parse instead of double-mapping, lazy-load `Kinds`, and short-circuit `overrides::scan` when no flat override files exist. Keep `myp.rs`, `overlay.rs`, and `package.rs` intact.

**Acceptance criteria:**
- VFS index RAM reduced by >= 50 MB; cold/warm `Install::open` time reduced by >= 50%.

---

## 5. Complete Targeted Optimizations List (`OPT-01` through `OPT-38`)

Every targeted optimization discovered across all 22 crates is listed below with exact locations and fixes.

### App, HUD, Talk, and Music (`OPT-01`..`OPT-09`)

- **`OPT-01` [DONE in `8bd4900`]** (`crates/openhero/src/flash/mod.rs:1840-1866, 2139-2254`, `sync_panels`): Whenever integer `(x, z)` changes (every ~1 m walked), synchronously allocates a 4 MB `Vec<u8>` and runs 1,048,576 `sample_bilinear` calls on the main thread for `rtt_worldmap` **even when `overlay.map_open == false`**, plus 65,536 samples for `rtt_smallmap`, sending 4.25 MB to `HudThread`. **Fix:** Pre-scale the area map once on load; skip `rtt_worldmap` when `!overlay.map_open`; move minimap cropping off the main thread. *(Resolved in `8bd4900`: 1024px base pre-scaled on background loader and skipped when closed.)*
- **`OPT-02` [DONE in `8bd4900`]** (`crates/openhero/src/flash/portraits.rs:87-145` & `portrait.rs:173-205`): Portrait cameras freeze after 12 frames, yet `portraits.rs` keeps two persistent `Readback::texture` entities running every frame forever, performing 2 GPU→CPU readbacks and 73,728 `f32::sqrt()` calls/frame (`mask_circle`) just to discard identical frames. `portrait.rs::mark_pieces` walks all `Body` child trees every frame. **Fix:** Spawn one-shot `Readback::texture` only on portrait capture completion and despawn on `ReadbackComplete`; filter `mark_pieces` with `Added<Mesh3d>`. *(Resolved in `8bd4900`.)*
- **`OPT-03` [DONE in `8bd4900`]** (`crates/viewer_hud/src/lib.rs:1771-2207`, `flash.rs:2536-2545`, `main.rs:8558-8574`, `menubar_ui.rs:383-386`): `viewer_hud::apply` unconditionally writes `mut Visibility` (~150+ entities) and `mut Node` (`bottom`, `width`) every frame, triggering Bevy's Taffy layout solver every frame. When `flash_hud` is active, `hud::apply` and `hide_own_combat_panels` ping-pong combat visibility twice per frame while allocating ~120 `String`s/frame. `menubar_ui::update_dock` also writes `Visibility::Hidden` unconditionally. **Fix:** Skip `build_hud`/`Kind::Combat` when `flash_hud` is active; guard all `Visibility` and `Node` writes with `!=`; only spawn fallback combat HUD when `OPENHERO_FLASH_HUD=0`. *(Resolved in `8bd4900`.)*
- **`OPT-04` [DONE in `8bd4900`]** (`crates/swtor_world/src/sfx.rs:119-173, 300-321`): `SoundBanks::media_wem` re-reads and re-decompresses the entire multi-MB media `.bnk` from `.tor` on *every single sound lookup*; `SoundBanks::load` parses logic banks single-threaded. **Fix:** Cache decompressed media `.bnk` bytes (bounded LRU) and parallelize `SoundBanks::load` with `std::thread::scope`. *(Resolved in `8bd4900`: parallel logic banks + 16-bank media cache. `OPT-26` `wwise.rs` codebook cache remains open.)*
- **`OPT-05` [PARTIAL in `8bd4900`]** (`crates/viewer_talk/src/lib.rs:94-128, 215-225, 448-465, 701` & `crates/viewer_music/src/lib.rs:52-67, 104, 197`): `open_conversation` (and `film`) calls `Install::find`/`Install::open`/`PrototypeCatalog::new` from scratch on the main thread instead of reusing `SharedInstall`/`SharedCatalog`; `node_lines` re-parses the full `.stb` on every node; `speak` re-parses `.acb` and decodes WEM→Ogg synchronously per line. `viewer_music` calls `std::env::var` every frame (`music_enabled`, `music_base_volume`), decodes full WEM tracks synchronously on the main thread, and never evicts `MusicPlayer::cache`. **Fix:** Reuse `SharedInstall`/`SharedCatalog`, cache parsed `.stb`/`.acb`, decode WEM off-thread, cache env vars in `OnceLock`, and bound `MusicPlayer::cache`. *(Done in `8bd4900`: shared `Install`/`Catalog`, `.stb` cache, `OnceLock` music env vars, and 16-entry `MusicPlayer::cache` cap on the main load path. **Still open:** `.acb` caching and off-thread WEM→Ogg decoding in `viewer_talk::speak` and `viewer_music`.)*
- **`OPT-06` [DONE in `8bd4900`]** (`crates/openhero/src/main.rs:324-388, 1377, 5914-5934, 6169, 7119`, `flash.rs:547, 595, 1807`, `viewer_hud/src/uiart.rs:141`, `spawner.rs:101`): `tor_vfs::Install::open` is called 5 separate times; `std::env::var` is called 15+ times per frame (11 `OPENHERO_FPS_LOG` `run_if`s + `OPENHERO_SHOT_KEYS`, `OPENHERO_STEER_LOG`, `OPENHERO_SPAWN`, etc.). **Fix:** Create `SharedInstall` once in `main()`/`PreStartup` and parse all env flags once into a `Config` resource. *(Resolved in `8bd4900`.)*
- **`OPT-07` (`crates/openhero/src/flash/mod.rs:691-711, 1693-1892`):** `pointer()` rebuilds `build_options` (cloning disciplines/loadouts/players, ~40+ `String`s), `build_dialog`, and `build_hotkeys` (24 `String`s) every frame; `sync_panels()` rebuilds `MissionEntry` vecs, `MapInfo`, and `CharacterSheetInfo` (9 `format!` strings) every frame just to diff `!=`. **Fix:** Dirty-track underlying game state changes instead of rebuilding every frame.
- **`OPT-08` (`crates/openhero/src/flash/mod.rs:1608-1610, 2321-2347`):** Whenever any ability's `in_range` flips (walking across 4 m/10 m/30 m), `send_bar()` clears all 72 quickslots (`onChangedQuickSlot(0, null)`) and re-sends every ability's full metadata and icon lookup. **Fix:** Diff per-slot and send targeted range/state updates.
- **`OPT-09` (`crates/flash_hud/src/lib.rs:1384-1390`, `convert.rs`, `game.rs:216-260`):** `FlashHud::advance()` calls `reveal_loaded_panel_windows` and `fix_stretched_edit_texts` on every tick once `Stage::Ready`. **Fix:** Only run on panel open or viewport resize.

### `swtor_world` (`OPT-10`..`OPT-21`)

- **`OPT-10` (`crates/swtor_world/src/occlusion.rs:191-253, 291-361, 471-691`):** `View::project` recomputes `(fov_y.to_radians() * 0.5).tan()` 16 times per prop per frame (`sight` + `cells`); `Occlusion::add` recomputes `self.turn.inverse()` up to 2,304 times per occluder; `occluder_cells` allocates 13 `Vec`s per occluder and ignores `occluder.turn`; `Occlusion::new` and `PropBudget::select` allocate fresh `Vec`s every frame. **Fix:** Precompute `tan_half_fov`, hoist `turn.inverse()`, reuse scratch buffers, use squared distance in `PropBudget::select`.
- **`OPT-11` (`crates/swtor_combat_data/src/fx.rs:1133-1196`):** `model_materials_info` calls full `fmt_swtor::gr2::read` (parsing vertices/indices/skeletons) only to inspect `model.materials`, and `.prt`/`.gr2`/`.mat` reads are uncached. **Fix:** Use `fmt_swtor::gr2::materials(&bytes)` and add a per-load cache.
- **`OPT-12` (`crates/swtor_story/src/quests.rs:140-142, 404-476`):** `Missions::get(id)` linearly scans 9,463 missions; `string_table` stores duplicate `String`s in `exact` and `page` maps; `Missions::reindex` touches hundreds of buckets pinning `catalog.bucket_cache`. **Fix:** Add `by_id: HashMap<u64, usize>`, share `Arc<str>`, and rely on bounded LRU in `RW-05`.
- **`OPT-13` (`crates/swtor_story/src/cutscene.rs:57-94`, `lighting.rs:1002-1030, 1101-1127`, `lights.rs:211-266`):** `cutscene::area_stages` re-reads `area.dat` + all `{room}.dat` sequentially with O(A) `area.asset()`; `lighting::of_area_from` re-runs `room_zones_from`; `lighting::props_box` uses 3 full `sort_by`s instead of `select_nth_unstable_by`; `lights::walk` duplicates `ParsedArea::read`. **Fix:** Pass `&ParsedArea` + `asset_map()`, pass precomputed zones, use `select_nth_unstable_by`.
- **`OPT-14` (`crates/swtor_world/src/areas.rs:28, 292-339`, `spawners.rs:212-239`, `placeables.rs:172-191`):** `Placed::model` uses `Rc<gr2::Model>` (blocking `Send`/`Sync` parallelism); `placed_parts` recomputes `part_bounds` per placement; `spawners::world_transform` allocates a `HashSet` even when `parent()` is `None`; `placeables::area_models_with_placeables` reads `ParsedArea` twice. **Fix:** Switch to `Arc<gr2::Model>`, cache `part_bounds` per model, lazy-init `HashSet`.
- **`OPT-15` (`crates/swtor_world/src/clips.rs:134-163, 435-456, 635-643`, `actions.rs:140-165`):** `game_clip_names` does a full 812k-entry archive sweep; `library_clip` clones all clip names and calls `read_prefix` instead of `locate`; `readable_clip` decodes `.jba` twice; `actions::resolve_network_clips` re-reads/re-parses `.mph` (~83 ms each) with no cache. **Fix:** Cache `.mph` networks, use `locate()`, avoid double `.jba` decode, index clip names from known/manifest list.
- **`OPT-16` (`crates/swtor_combat_data/src/classes.rs:81-94`, `companions.rs:81-97`):** Both re-parse binary `.stb` files via `stb::read` on every single lookup. **Fix:** Parse once into a `HashMap<u64, String>`.
- **`OPT-17` (`crates/swtor_world/src/creator.rs:721-767, 1326-1382`):** `Catalog::read` parses `head/index.xml` twice; `Creator::lines()` calls `options()` twice per part (20 filter+sort+alloc passes per UI redraw). **Fix:** Parse once and cache `options()` per `(body, species)`.
- **`OPT-18` (`crates/swtor_world/src/music.rs:366-384`):** `read_track_ogg` re-reads and re-parses the entire `music_media.bnk` on every embedded track load. **Fix:** Cache parsed bank index/bytes.
- **`OPT-19` (`crates/swtor_combat_data/src/combat.rs:147-199`):** `read_loadout_from_install` performs a full 812k-entry archive sweep (subsumed by `RW-05` `PINF`/`PBCK` catalog).
- **`OPT-20` (`crates/swtor_world/src/skin.rs:199-226`):** `skinned()` recomputes `joint_matrix(ib, w)` per vertex per weight instead of precomputing the joint matrix palette once.
- **`OPT-21` (`crates/swtor_world/src/terrain.rs:170-179`, `arealist.rs:126-132`, `models.rs:88-106`):** `PlacedTile::bounds` allocates a 4,096-element `Vec<V3>` just to fold min/max; `arealist::resolve_ids` reads `area.dat` sequentially; `mannequin_joints` builds a `HashMap` per call.

### `tor_vfs`, `fmt_swtor`, and `swtor_prep` (`OPT-22`..`OPT-27`)

- **`OPT-22` (`crates/tor_vfs/src/hash.rs:94-108`, `lib.rs:878, 891`, `myp.rs:218-238`):** Every VFS path lookup allocates 3–4 heap `String`s (`replace`, `to_ascii_lowercase`, `format!`, second `to_ascii_lowercase`); `read_prefix` reads entire override files from disk via `fs::read` before truncating; pure-Rust `miniz_oxide` and `ruzstd` are slower than `flate2`/`zlib-rs` and native `zstd`. **Fix:** Add zero-alloc `file_hash_normalized(&str)`, read only `n` bytes for override prefix, add `read_into(&mut Vec<u8>)`, and evaluate `zlib-rs` + native `zstd` (ensuring no AVX2).
- **`OPT-23` (`crates/fmt_swtor/src/mph.rs:122, 151-170, 336-340`):** `Clip::bones: Vec<String>` duplicates ~100 bone name `String`s across ~2,000+ clips (~200k+ allocations per `anim_library.mph`); `bones_for`/`events_for` linearly scan and allocate lowercased strings per lookup; `parse_network_def_strings` uses `O(N^2)` dedup. **Fix:** Store `Vec<u16>` bone indices into `Rig::bones`, index clips in a `HashMap`, use `HashSet` for dedup.
- **`OPT-24` (`crates/fmt_swtor/src/gr2/mod.rs:108-118, 158-183, 385-400, 742-772`):** `half(u16)` calls `2f32.powi(...)` per UV component instead of IEEE-754 bit math; `Vertex` is 84 bytes even for 24-byte static 1-UV props; `read_mesh` branches on `Option` inside the per-vertex loop; `Mesh::submeshes()` allocates per-face `Vec<Option<u32>>`. **Fix:** Bit-twiddling `half()`, split/compact static vertex format, slice contiguous piece ranges.
- **`OPT-25` (`crates/fmt_swtor/src/jba.rs:289, 470, 660-673, 726-741` & `facefx.rs:797-828, 878-915`):** `jba::read`/`read_jawb` allocate `vec![resting; frames]` even for static bones (~90% of bones); `pose_at`/`skeleton_pose_at` allocate 2 `Vec`s/frame; `SkeletonSpace::rotation` calls `sin_cos()` per bone per frame instead of a `const`. `facefx::node_values` does `O(curves × nodes)` string search + 2 `Vec` allocs/frame; `bone_poses` clones bone `String`s per frame. **Fix:** Store static bone constant separately, pre-index FaceFX curves to node indices, write poses into caller scratch buffers.
- **`OPT-26` (`crates/fmt_swtor/src/wwise.rs:138-161` & `hms.rs:212-231`):** `wwise::to_ogg` rebuilds `CodebookLibrary` from scratch on every `.wem` conversion and runs full Vorbis `validate(&out)` on every clip. `hms::extract_lod` uses `BTreeSet<[u16; 3]>` (~3.5M B-tree insertions on Tython). **Fix:** Cache codebooks in `OnceLock`, make `validate` debug/test-only, replace `BTreeSet` with `HashSet` or sort+dedup.
- **`OPT-27` (`crates/swtor_prep/src/conventions.rs:290-381`, `combat.rs:727-731`, `stats.rs:1-455`, `camera.rs`):** `conventions::find` calls `head_height` (and `framed`, allocating `Vec<&ActorMark>`) inside a 6,912-iteration loop (~100k+ Vec allocations); `Buffs::advance` allocates 2 `Vec<Buff>`s via `.partition()` every sim tick even when 0 buffs expire; `stats.rs:1-455` and `camera.rs` (`PlacedCamera`, `clip_numbers`) contain dead KJK-adapter code. **Fix:** Hoist `head_height` over the 6 `up` values, retain buffs in place with `Vec::retain`, prune dead KJK code.

### Viewer Shaders, Lighting, and Bodies (`OPT-28`..`OPT-31`)

- **`OPT-28` (`crates/viewer/src/skin.wgsl:100, 112` & `eye.wgsl:120, 134`):** Both fragment shaders invoke `apply_pbr_lighting(...)` **twice per pixel**, doubling clustered light-loop, shadow-map, and IBL cost. **Fix:** Replace the second pass with a single-pass wrapped-diffuse / pre-integrated SSS approximation (skin) and single-pass split normal (eye).
- **`OPT-29` (`crates/viewer/src/colorcube.rs:259, 281-292`, `colorcube.wgsl:43-45`, `hologram.rs:153`):** `apply_colorcube` calls `std::env::var_os("OPENHERO_NO_GRADE")` and allocates a new GPU `BindGroup` every frame; `colorcube.wgsl` always samples both 3D LUTs even when `params.blend == 0.0` or `1.0`; `hologram.rs` calls `holograms.add(...)` per descendant mesh with no cache. **Fix:** Cache env flag in `OnceLock`, cache `BindGroup` by view/LUT IDs, branch on uniform `blend`, cache hologram materials by source `AssetId`.
- **`OPT-30` (`crates/viewer_lighting/src/lib.rs:553, 733-801, 845-848`):** `shadow_near_lamps` mutably iterates all `RoomLamp` and `FxAreaLamp` entities every frame even after fades settle and allocates `active_room.map(str::to_ascii_lowercase)`; `update_room_lighting` removes `GeneratedEnvironmentMapLight` every frame while `studio.active`. **Fix:** Track active/fading lamps, avoid per-frame lowercase alloc, guard studio-mode removal to transitions, and consider tuning `DEFAULT_MAX_ACTIVE_LAMPS` (96).
- **`OPT-31` (`crates/viewer_bodies/src/lib.rs:703, 1577, 2970, 4692-4715, 4741` & `driven.rs:122-129`):** Cache `OPENHERO_DRIVER`/`OPENHERO_STOW` in `OnceLock`; pass shared `OutfitMeshCache` into `dress_unit`; deduplicate double `clips::library` read in `ClipBank::clip` and decode `.jba` off-thread; share one `Capsule3d` mesh in `weapon_assets`; collapse 3-entity blaster bolts (`fly_bolts`) into 1 shader-driven capsule.

### Simulation, Physics, Input, Store, Tools, and Console (`OPT-32`..`OPT-38`)

- **`OPT-32` [DONE in `061c87e`]** (`crates/sim/src/ai.rs`, `crates/sim/src/lib.rs`, `crates/sim/src/reaction.rs`): Added self-healing `unit_index` and `ability_index` lookups on `World` with ID validation and rebuild fallback, added `WorldScratch` reusable buffers to eliminate steady-state heap allocations across `step`, `tick_periodics`, `record_heal_threat`, `collect_aoe_targets_into`, `recharge`, `land_flights`, `deflect`, `use_ability`, and `reaction.rs`, replaced `track_combat`'s `O(N^2)` loop with an `O(N)` pass, and replaced `ai::turn`'s `O(N^2)` idle aggro scan with a reusable 2D `AggroGrid` (alongside zero-clone `ai::act` and `ai::turn`).
- **`OPT-33` [DONE in `9fa9d58`, `061c87e`]** (`crates/physics/src/cloth.rs`, `ragdoll/world.rs`, `ragdoll/auto.rs`, `crates/swtor_physics/src/cloth.rs`): Added capsule AABB early-outs and 2% `max_step` tolerance (`9fa9d58`), then added `ClothSim::bone_transforms_into` and buffer-reusing `ClothInstance::joint_matrices_metres` / `joint_matrices_metres_into`, replaced duplicate `corners`/`cells`/`wide` level storage in `ragdoll::World` with Rapier `TriMesh::bvh()` traversal (`visit_crossings`), eliminated per-step heap allocations across `kept_near_in_place`, `visit_crossings`, `slept`, `fill_touching`, `settle`, `limit_twists`, and `drive`, and accelerated `ragdoll/auto.rs::seam()` with a BVH over `held` vertices plus reusable `SeamScratch` buffers.
- **`OPT-34` (`crates/input/src/lib.rs:50-54, 642-689, 761-766`):** `Mapper::finish` clones `self.frame.held: HashSet<Action>` every frame; `Source::Key(String)` clones heap strings during binding lookups. **Fix:** Use a compact bitset for `held` and an enum/`&'static str` key representation.
- **`OPT-35` (`crates/store/src/lib.rs:141-146, 409-413`):** `Store::get` opens every cached file a second time with `append(true)` and writes mtime on every single cache hit. **Fix:** Only update mtime if older than 24 hours.
- **`OPT-36` (`crates/looktool/src/main.rs:241-328, 398-437, 529-564, 741-772, 915, 1028-1068, 1291-1352`, `scene.rs:364-370, 408-449`, `gl.rs:308-327`, `thumbs.rs:77-181`):** `npc_panel` allocates lowercased strings for 10k+ NPCs and renders unvirtualized rows every frame; `picker_window` clones the entire `Index` every frame; `refresh_preview` re-parses `skincolor`/`garmenthue` XMLs on every selection; `start_pictures` runs thousands of `fs::metadata` syscalls on UI thread and opens `Install` 3x total; `poll_walk` reads 40 `.bkt` files/frame on UI thread; `scene.rs` duplicates submesh vertices and clones `decoded.rgba`; `gl.rs` calls `get_uniform_location` 10x/frame. **Fix:** Virtualize via `show_rows` + cached filter indices, share `Arc<Install>` and `Arc<Index>`, cache XMLs and GL uniform locations, move `poll_walk` off UI thread.
- **`OPT-37` (`crates/cli/src/probe.rs:176-179, 235-250`, `main.rs:1-4356, 3154-3165`):** `tor probe` spawns 12+ sequential child `tor` processes (each reopening `.tor` VFS and rebuilding `PrototypeCatalog`); `gom()` parses `client.gom` twice; `main.rs` is a 4,356-line monolith with ad-hoc JSON formatting across 12+ files. **Fix:** Run probe steps in-process sharing one `Install` + `PrototypeCatalog`, remove duplicate `schema::read`.
- **`OPT-38` (`crates/console/src/lib.rs:252-264`, `vitals.rs:168-205`):** Opt-in benchmark harness only; `count_pipelines` iterates `PipelineCache` 3x/frame and `count_gpu_objects` calls `generate_report()` every 30 frames under a lock. **Fix:** Collapse to 1 pass and gate behind `DumpDue`.

### Combat VFX Merge Additions (`4d55841..9719b92`, `OPT-39`..`OPT-47`)

- **`OPT-39` [DONE in `8bd4900`]** (High — Bug + Perf; `crates/viewer_bodies/src/fx.rs:4466-4509` & `crates/openhero/src/portrait.rs:173-205`): `spawn_projector_node` spawns `K` skinned decal overlay entities (6–12 per character) as children of `body` with `Mesh3d` and **no `RenderLayers`**. Next frame, `portrait::mark_pieces` finds `(With<Mesh3d>, Without<RenderLayers>)`, inserts `PORTRAIT_LAYER`, and re-arms `snap.player_frames_left = 12` / `snap.target_frames_left = 12`, waking the offscreen portrait camera for 12 frames on every Force shield/hit flash/debuff decal and rendering decal shells into the HUD portrait. **Fix:** Insert `RenderLayers::from_layers(&[0, 2])` on FX decal shells and filter `Without<FxNode>` in `portrait::mark_pieces`. *(Resolved in `8bd4900`.)*
- **`OPT-40` [DONE in `8bd4900`]** (High — Main-thread Stall + Wasted RAM; `crates/openhero/src/main.rs:2147-2231`, `crates/viewer_music/src/sfx.rs:23`): On first trigger of any `_fx3DSoundList` / `_fxSoundList` / combat grunt event, `play_fx_sounds` synchronously runs `banks.0.ogg(&install.0, sref)` (WEM→OGG decode) on the **main thread** inside `Update` for *every* variation in `banks.0.event(&ev.start_event)`, yet line `2200` hardcodes `AudioPlayer(choices[0].clone())` — so `choices[1..]` are decoded and uploaded to `Assets<AudioSource>` and never played. `step_fx_sound_fades` (`2215-2231`) also calls `sink.set_volume(...)` every frame forever after `fade_in` finishes. **Fix:** Preload or async-decode FX sounds on `AsyncComputeTaskPool`, only decode needed variations (or randomize index), and remove `FxSoundFade` once fading completes. *(Resolved in `8bd4900`.)*
- **`OPT-41` [DONE in `8bd4900`]** (Medium — Redundant Work + Leak; `crates/viewer_bodies/src/fx.rs:4393-4412, 4466-4509, 4656-4700, 5442-5478`): `FxDecalShell` is attached to all `K` piece overlays, so `step_decal_shells` calls `decal_materials.get_mut` `K` times/frame (6–12×) on the same shared `ProjectorDecalMaterial`. Because overlays spawn inside `commands.queue(...)`, they are never added to `inst.owned` and stay stuck on cancelled casts or corpses for up to 4.0 s. The paired UVSPACE `PointLight` (`4393-4412`) also omits `RenderLayers::layer(2)`, lighting nearby world geometry. Similarly, `DUAL_PLANAR`/`CYLINDER` ground projectors (`4656-4700`) mutate their shared `StandardMaterial` twice per frame. **Fix:** Drive shared `ProjectorDecalMaterial` from one controller entity registered in `inst.owned`, and add `RenderLayers::layer(2)` to the UVSPACE light. *(Resolved in `8bd4900`.)*
- **`OPT-42` [DONE in `8bd4900`]** (Medium — Bug; `crates/viewer_bodies/src/fx.rs:4169-4193, 6248-6268`): `FxContinuousEmitter` does not store `gpu_mask_tex`, so all particles emitted after the initial burst hardcode `has_mask: 0` and `mask_texture: None`, and `needs_soft_ext` omits the mask check. **Fix:** Store `gpu_mask_tex` on `FxContinuousEmitter` and pass it in `step_fx`. *(Resolved in `8bd4900`.)*
- **`OPT-43` [DONE in `8bd4900`]** (Low — Bug; `crates/viewer_bodies/src/fx.rs:127, 1797-1844`): `inst.age <= dt * 1.5` can double-fire `inst.spec.sounds` on a frame-time spike (e.g., 16 ms followed by 40 ms), and `AttenuatedSoundEvent::stop_event` is populated but never read. **Fix:** Replace with a `sounds_fired: bool` flag on `FxInstance` and wire `stop_event`. *(Resolved in `8bd4900`.)*
- **`OPT-44` [DONE in `8bd4900`]** (Low-Medium; `crates/viewer_bodies/src/fx.rs:1588-1590, 1881`): `rolled_target_bones` and `implicit_bindings` (`Arc::make_mut(&mut inst.spec)`) deep-clone the entire `ResolvedFx` struct on cast / first tick. **Fix:** Store per-instance target-bone override and resolved implicit parameters on `FxInstance`. *(Resolved in `8bd4900`.)*
- **`OPT-45` [DONE in `8bd4900`]** (Low — Load-time; `crates/openhero/src/main.rs:1998, 2010, 2023, 2112, 2138`): `ability_clips_and_fx` caches `clip_length` via `cached_clip_len` (`1889`) but calls `clip_trigger_times` repeatedly per FX/stop/hit_note/weapon_event/voice_cue without caching `.jba` reads. **Fix:** Cache `clip_trigger_times` alongside `cached_clip_len`. *(Resolved in `8bd4900`.)*
- **`OPT-46` [PARTIAL / Bug Fixed in `8bd4900`]** (Medium — Load-time + Latent Bug; `crates/fmt_swtor/src/gom/epp.rs:505-524, 675-714, 924-973, 1040-1136`): Note that `epp.rs` is a load-time GOM parser, not a per-frame VM. `read()` calls `map_get` 10–15+ times per command with linear `&[Field]` scans; Pass 1 and Pass 2 duplicate `ROLL` list parsing; `L1040-1061` clones `script.triggers` and does `O(N*T)` scans instead of a flat `Vec<Option<u32>>` indexed by step; `fx_params` (`1068-1136`) double-allocates `String`s instead of borrowing `&str`. **Latent bug (`L1047-1061`):** `.trigger` is populated on `effects`, `actions`, `stop_effects`, `camera_shakes`, and `hit_notes`, but omitted on `weapon_events`, `voice_cues`, `rolls`, `increments`, and `dye_overrides` (leaving them `None`). *(Done in `8bd4900`: flat step trigger table and `.trigger` populated on all remaining command types. **Still open:** `map_get` linear `&[Field]` scans, Pass 1/Pass 2 `ROLL` duplication, and `fx_params` string borrowing.)*
- **`OPT-47` (Low-Medium; `crates/swtor_combat_data/src/fx.rs:52-61, 95-119, 149-168, 835, 859, 1827, 2033-2068, 2131-3435`):** `resolve_xml` builds `out.transformers` and `out.arcs` and redundantly re-resolves and clones copies into every emitter, model, and projector; `parse_trigger`, `parse_transform_curve`, `parse_collision_response`, `apply_params`, `model_materials_info`, and `resolve_xml` allocate `.to_ascii_uppercase()`/`.to_ascii_lowercase()` `String`s instead of using `eq_ignore_ascii_case`.

---

## 6. Solid Crates and Modules (Do Not Rewrite)

- **`crates/play`** (`lib.rs`, `camera.rs`, `motion.rs`, `queue.rs`, `repeat.rs`, `rotation.rs`, `steer.rs`, `targeting.rs`): Allocation-free hot paths.
- **`crates/tuning`** (`lib.rs`, `sets.rs`): Lightweight 2 Hz mtime polling (callers in hot loops should hoist `Tunable::current()` per frame).
- **`crates/openhero/src/control.rs`** & **`crates/console`**: Opt-in harnesses with zero cost in normal play.
- **`crates/viewer_lighting/src/lib.rs`** (overall architecture): Already throttles with hysteresis and `OnceLock` env vars (needs only `OPT-30`).
- **`crates/viewer_music/src/sfx.rs`**: Clean, preloaded handles capped at `MOST_SOUNDS = 24`.
- **`crates/viewer/src/{stages,drawn,tune,display,setup,chooser,crash,state,lib,terrain,saber,vegetation,terrain_hms}.rs`** and **`{saber,vegetation,terrain_hms}.wgsl`**: Clean, single-pass, lightweight (only evict `Upgraded*` caches on area unload).
- **`crates/tor_vfs/src/{myp,known,overlay,package}.rs`**: Clean archive/overlay layers (only codec choice in `OPT-22`).
- **`crates/fmt_swtor/src/{acb,amx,area,clo,cnv,fxspec,gfx,gr2,hms,qst,stb,stg,swf,animsettings,appearance_xml,charspec,envmat,fxnode,mapnotes,math,palette,scpt,tex,ui_xml}.rs`**: Solid parsers (only minor tweaks in `OPT-24`..`OPT-26` and streaming XML in `RW-06`).
- **`crates/swtor_world/src/{abilities,arsenal,camera_table,clipset,cloth,conditions,driver,encounter,face,lib,loadout,looks,preset,retarget,sampler,talk,ui}.rs`**: Clean, lightweight modules.
- **`crates/physics/src/ragdoll/{body,humanoid,cut,probes}.rs`**, **`crates/sim/src/{autopilot,defeat,demo,quests,resolve}.rs`**, **`crates/input/src/options.rs`**, and **`crates/looktool/src/{manager,modpkg,npcs,preview,record,settings,thumbcache,zipw}.rs`**: Clean and solid.
- **Combat VFX merge additions that are solid (`4d55841..9719b92`):** `crates/viewer_fx/src/projector_decal.wgsl` (lightweight unlit Fresnel shader), `crates/viewer_fx/src/soft_particle.wgsl` (cleanly gated uniform branches), the skinned decal handle-reuse architecture (`3a8acaf`, once `OPT-39` and `OPT-41` are fixed), character-only `RenderLayers::layer(2)` lights, `apply_camera_shake`, weapon loadouts/offhand equipment (`602fc87`), Flash HUD click activation (`9719b92`), `swtor_world/src/{actions,appearance,arsenal,materials}.rs` deltas, and offline `cli/examples/{vfx_census,vfx_inspect}.rs`.
