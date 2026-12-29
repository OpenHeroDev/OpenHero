# KJK Upstream Optimization & Rendering Candidates

> This is a list of ideas from a review of commits up to 2026-12-06, not the current state. A search of the code found no saved pipeline cache and no alpha-to-coverage, so those ideas are still open. The others were not checked. See [OPTIMIZATION-PLAN.md](OPTIMIZATION-PLAN.md) for later plans.

Review of [`kjk-engine/kjk`](https://github.com/kjk-engine/kjk) commits from **2026-11-06 to 2026-12-06** for techniques applicable to OpenHero (both share Bevy `0.19.1`, `crates/store`, `crates/physics`, and `crates/console` lineage).

---

## 1. High-Priority Performance & Optimization Pulls

### Persistent `wgpu::PipelineCache`, Parallel Shader Compile, & `shader_defs` Pruning (`5ba8505`, PR #1087)
- **What KJK changed:**
  - Vendored `bevy_render` / `bevy_shader` to replace the global `Mutex<ShaderCache>` with `RwLock<ShaderCache>` + per-`(AssetId<Shader>, ShaderDefVal[])` gates so `wesl::compile` runs concurrently across worker threads.
  - Wired `wgpu::PipelineCache` (`VkPipelineCache`) into `create_render_pipeline`, `create_compute_pipeline`, and `create_mesh_pipeline`, persisted on disk via `store::Store` (OpenHero already has `crates/store`).
  - Removed uniform-flag `shader_defs` (`HAS_FOG`, `HAS_ENVMAP`, `HAS_BUMP_OR_NORMAL`) already checked via uniform parameters, cutting pipeline variants (`135 -> 65`).
  - Read file size/mtime directly from `DirEntry::metadata` in directory scans (`DirIndex::build`) to avoid extra `std::fs::metadata` syscalls.
- **OpenHero mapping:** Directly targets OpenHero's `"first drawn frame: 1,680 ms"` shader-compile stall (`docs/LOADING-OPTIMIZATION.md`), prevents pipeline hitches as `RW-01` / `RW-02` add shaders, and improves directory scans in `crates/tor_vfs/src/overrides.rs` and `crates/looktool`.

### Particle Quad Trimming, Cutout Coverage Mips, & MSAA Alpha-to-Coverage (`f7a9b34`, PR #1068)
- **What KJK changed:**
  - **Particle quad trimming:** Computed per-cell, per-mip monotonic tight trim rects for particle flipbooks, cutting pre-discard blended particle overdraw by **24%** (`11.546 -> 8.776`) with zero visual difference.
  - **Cutout coverage mips & MSAA A2C:** Promoted eligible binary-alpha surfaces to cutouts, rescaled BC3/RGBA8 alpha mips in-place (`0.35` cutoff, preserving mip 0), and added `fwidth`-sharpened `ALPHA_TO_COVERAGE` for crisp foliage/grating edges under MSAA.
- **OpenHero mapping:** Pairs directly with **`RW-02`** (Instanced Combat & Particle FX Engine) and strengthens OpenHero's existing foliage/cut-out leaf mip handling (`3354a1b`).

### Tight FX Frustum Bounds & Overdraw/Oracle Verification Tooling (`3ac8ad5`, PR #1064)
- **What KJK changed:**
  - Replaced `NoFrustumCulling` on saber trails, `ShaderMeshes`, glow/hologram shells, and particle emitters with synced world-space `(Aabb, NoAutoAabb)`.
  - Added `KJK_OVERDRAW_DEBUG` heatmap modes and standalone stdlib Python regression tools (`overdraw.py`, `oracle_diff.py`) checking worst L1, P99.9, 4-connected error clusters, and temporal shimmer.
- **OpenHero mapping:** Enables proper frustum culling on FX/trails (`RW-02`) and provides automated visual-diff verification when implementing **`RW-01`** (GPU-compressed DDS) and **`RW-02`**.

### Two-Pass `room_shadow` & Room-Visibility Shadow Culling (`fbe0c8e`, PR #1022; `3ac8ad5`, PR #1064)
- **What KJK changed:**
  - Stored tile light reach in `GpuTile.depth.w`, rejected fragments behind the near plane or past light reach, and split `room_shadow` into two passes so non-casting lights are skipped when no caster occludes a pixel.
  - Added `reaches_visible_room` bitmask culling and `shadow_volume_in_frustum` so sealed-off rooms' casters are skipped while offscreen casters whose shadows enter the view stay active.
- **OpenHero mapping:** Useful if OpenHero expands local lamp shadows beyond the current 4-caster budget (`OPT-30`).

---

## 2. Build & Upscaling Improvements

- **Release CI speedups (`cac95cb`, PR #1036):** Adding `RUSTFLAGS=-Clinker=lld-link` and Windows Defender exclusions for `.cargo` / workspace in `.github/workflows/release.yml` speeds up Windows release builds. *(Note: KJK's `403bccc` `packed-refs` build-script fix is not needed since OpenHero has no `build.rs` files.)*
- **FSR 3.1 upscaling (`b71e1ae`, PR #1071):** Cross-platform upscaling pass if OpenHero targets higher 1440p/4K frame rates on dense outdoor zones such as Tython.

---

## 3. Character & Animation Polish (Lower Priority)

- **`ec52deb` (PR #935):** Slope foot-planting, natural head turns, and smoother animation transitions.
- **`d19536f` (PR #997) & `6dd767a` (PR #917):** `hilt_stow` pelvis-tilt fix and dangling holstered lightsabers.
- **`0344676` (PR #736):** Robe and cape physics tuning.

---

## 4. Defer for Now

- **Bevy `0.20` upgrade (`3530509`, PR #1014):** KJK measured ~26% slower cold shader-pipeline creation on Bevy `0.20` (mitigated only by `5ba8505`'s persistent disk `PipelineCache`). OpenHero should finish `RW-01`, `RW-02`, and `RW-04` on Bevy `0.19.1` before considering a Bevy `0.20` upgrade.
