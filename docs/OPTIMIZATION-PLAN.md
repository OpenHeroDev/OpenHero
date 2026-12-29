---
schema_version: "1.0.0"
document_type: optimization_and_crate_split_plan
generated_at: "2026-12-22"
repository: "."
branch: main
repo_commit: "b95c383"
workspace_metrics:
  crates: 22
  files: 639
  loc: 425274
  third_party_summary:
    ruffle_files: 570
    ruffle_loc: 227079
    ruffle_workspace_status: "excluded_from_root_workspace"
  critical_path:
    - fmt_swtor
    - swtor_prep
    - sim
    - swtor_world
    - viewer
    - viewer_bodies
    - viewer_talk
    - openhero
hard_constraints:
  no_avx2: "Never emit AVX2 instructions, never set target-cpu=native or x86-64-v3, and never use AVX2 intrinsics because AVX2 crashes Freebuff on this machine."
  cpu_cap: "Cap compilation to 9 logical threads (75 percent of 12 logical threads) via jobs = 9 in Cargo configuration, -j9 for native tools, or systemd-run --user --scope -p CPUQuota=900%."
  seeded_build_folder: "Never cold-build Bevy or external crates, never run cargo clean on target-box, and never change the linker, RUSTFLAGS, external crate profile settings, or Bevy features on a copied target-box folder."
  viewer_quick_incremental: "Every new plugin crate split from openhero, viewer_bodies, or viewer must be added to scripts/viewer-quick.sh with a matching --config profile.release.package.<crate>.incremental=true line and must only use existing workspace dependencies and features."
  test_invocation: "Run viewer unit tests with -p openhero or -p viewer_<name> rather than -p viewer alone, and bound ad-hoc tests with memory and time limits."
  worktree_policy: "Ask the user before creating a new git worktree and merge worktree branches into main only when the user requests it."
summary:
  total_actionable_packages: 29
  keep_whole_decisions: 18
  total_crate_decisions: 22
  by_phase:
    P0: 11
    P1: 10
    P2: 7
    P3: 1
  by_category:
    crate_split: 4
    ecs: 4
    rendering: 4
    flash_hud: 4
    audio: 3
    io_loading: 7
    simulation: 2
    parsing_memory: 1
  by_crate_decision:
    split_now: 2
    split_later: 2
    keep_whole: 18
---

# OpenHero Optimization and Crate Splitting Plan

> This is a plan of 2026-12-22, not the current state, and its `status` fields were not updated. `SPLIT-01` and `SPLIT-03` are done. `SPLIT-02` is done except for `viewer_flash`, which does not exist: the Flash code is still in `openhero`. `SPLIT-04` is not done. The other items were not checked. Source paths were updated after crates were split. Line numbers are from the review date. See [DEVELOPMENT.md](DEVELOPMENT.md) for the crates today.

This document defines the machine-readable optimization and crate-splitting plan for the OpenHero workspace at commit `b95c383` on December 22, 2026. The workspace now spans 22 Rust crates, 639 source files, and 425,274 lines of Rust code, plus 570 files and 227,079 lines inside the vendored `third_party/ruffle` workspace. That represents a 2.6-times growth in workspace source size since the December 14, 2026 audit recorded in `docs/OPTIMIZATION-AUDIT.md`.

Every actionable work package, every crate-split decision across all 22 workspace crates, and the phased execution schedule are encoded in fenced `yaml` blocks that any script can parse with PyYAML or `yq`. This plan complements and cross-references `docs/OPTIMIZATION-AUDIT.md` (`OPT-01` through `OPT-47` and `RW-01` through `RW-10`), `docs/OPTIMIZATION-AND-ISSUE-PLAN.md` (`OH-01` through `OH-16`), and `docs/FLASH-RUFFLE-RELIABILITY-AND-OPTIMIZATION-AUDIT.md` (`FA-01` through `FA-45`, `RP-01` through `RP-08`, `AV-01` through `AV-06`, `BR-01` through `BR-05`, `AS-01` through `AS-05`, and `IN-01` through `IN-03`) without duplicating or contradicting their identifiers.

## Workspace Metrics and Prior Audit Cross-Check

The workspace dependency graph reaches a maximum depth of eight crates along the critical path from `fmt_swtor` through `swtor_prep`, `sim`, `swtor_world`, `viewer`, `viewer_bodies`, and `viewer_talk` to `openhero`. Over the last 60 commits, `openhero` was touched 96 times, `swtor_world` was touched 33 times, `viewer_bodies` was touched 21 times, `sim` was touched 17 times, and `flash_hud` was touched 10 times. By contrast, `fmt_swtor` has the highest transitive fan-in at 13 dependents but recorded only 1 touch in 60 commits, so splitting `openhero` and `viewer_bodies` yields immediate compile-time relief while splitting `fmt_swtor` would add maintenance overhead for little gain.

`scripts/viewer-quick.sh` compiles `openhero` inside the `kjk-dev` distrobox container using `CARGO_TARGET_DIR=target-box` and passes `--config profile.release.package.<crate>.incremental=true` for `openhero`, `viewer`, `viewer_lighting`, `viewer_music`, `viewer_bodies`, `viewer_talk`, `viewer_hud`, and `physics`. Any new crate split out of `openhero`, `viewer_bodies`, or `viewer` must receive its own incremental configuration line in `scripts/viewer-quick.sh` and must not alter external crate features or Bevy features so copied `target-box/release` folders remain valid.

```yaml
prior_audit_cross_reference:
  optimization_audit:
    file: "docs/OPTIMIZATION-AUDIT.md"
    baseline_commit: "0897fcd"
    baseline_loc: 163795
    id_ranges: ["OPT-01..OPT-47", "RW-01..RW-10"]
    relationship: "This plan tracks remaining partial items from OPT-04, OPT-05, OPT-13, OPT-14, OPT-15, OPT-19, OPT-21, OPT-22, OPT-23, OPT-26, OPT-30, OPT-32, RW-02, RW-05, RW-07, RW-09, and RW-10, and adds workspace crate splitting after RW-08."
  issue_plan:
    file: "docs/OPTIMIZATION-AND-ISSUE-PLAN.md"
    baseline_commit: "a72d64c"
    id_ranges: ["OH-01..OH-16"]
    relationship: "Bug fixes and frame-time verification baselines in OH-01 through OH-16 remain separate correctness work; OH-01 provides the measurement harness recommended for verifying this plan."
  flash_ruffle_audit:
    file: "docs/FLASH-RUFFLE-RELIABILITY-AND-OPTIMIZATION-AUDIT.md"
    id_ranges: ["FA-01..FA-45", "RP-01..RP-08", "AV-01..AV-06", "BR-01..BR-05", "AS-01..AS-05", "IN-01..IN-03"]
    relationship: "This plan groups the highest-impact open Flash and Ruffle performance items into HUD-01 through HUD-04 and links ECS-01 and ECS-04 directly to AV-05 and AV-06."
```

## Schema Conventions

Every actionable work package in this document shares a uniform YAML object schema so automated tooling can filter by `phase`, `category`, `priority`, `crates`, or `dependencies`. Crate-split entries extend that base schema with `decision`, `source_crate`, `current_metrics`, `proposed_crates`, `coupling_blockers`, `dag_verification`, and `rollback_notes`. Keep-whole crate records use the same extended schema with `decision: keep_whole` and `status: no_action` so every one of the 22 crates in the workspace is accounted for in one consistent format.

```yaml
schema_enums:
  category:
    - crate_split
    - ecs
    - rendering
    - flash_hud
    - audio
    - io_loading
    - simulation
    - parsing_memory
  phase: [P0, P1, P2, P3]
  priority: [critical, high, medium, low]
  status: [planned, deferred, no_action]
  effort: [low, low_medium, medium, medium_high, high]
  risk: [low, low_medium, medium, medium_high, high]
  decision: [split_now, split_later, keep_whole]
```

## Actionable Crate Splits

Four workspace crates warrant crate-level splitting. Two splits (`SPLIT-01` for `viewer_bodies` and `SPLIT-02` for `openhero`) belong in Phase `P0` because those two crates dominate edit-compile-link loops today. One staged split (`SPLIT-03` for `swtor_world`) belongs in Phase `P2` because it touches 9 downstream crates and requires decoupling geometry from combat and physics first. One optional split (`SPLIT-04` for `viewer`) is deferred to Phase `P3` because `viewer` had only 3 touches in the last 60 commits.

```yaml
crate_split_packages:
  - id: SPLIT-01
    title: "Extract viewer_fx from viewer_bodies"
    category: crate_split
    phase: P0
    priority: critical
    status: planned
    related_audit_ids: ["RW-02"]
    crates: [viewer_bodies, viewer_fx, viewer_talk, openhero]
    targets:
      - file: "crates/viewer_fx/src/fx/mod.rs"
        lines: "1-102"
        symbols: ["hue_table", "FxScripts", "FxCues"]
      - file: "crates/viewer_bodies/src/lib.rs"
        lines: "84-103"
        symbols: ["BodiesPlugin::build", "SkinnedBody", "AnimationSet"]
      - file: "crates/viewer_bodies/src/driven.rs"
        lines: "1-3337"
        symbols: ["Driven"]
      - file: "scripts/viewer-quick.sh"
        lines: "29-40"
        symbols: ["quick"]
    problem: "The viewer_bodies crate holds 29 files and 39,906 lines of code, making it the slowest plugin crate in scripts/viewer-quick.sh at 7.7 seconds per rebuild and the third most-edited crate with 21 touches in 60 commits. Because viewer_talk depends on viewer_bodies, every edit to combat visual effects forces both viewer_bodies and viewer_talk to recompile."
    proposed_change: "Move the 16 files under crates/viewer_bodies/src/fx/ (18,302 lines) plus fx_eval.rs (865 lines), fx_budget.rs (251 lines), fx_batches.rs (45 lines), accum_trails.rs (142 lines), and distortion.rs (63 lines) into a new viewer_fx crate totaling 19,668 lines, or 20,888 lines if projectile_oracle.rs (452 lines) and blaster.rs (768 lines) move with it. Keep FxCues and FxScripts event queues in viewer_bodies or viewer so viewer_fx depends on viewer_bodies without reverse imports, register viewer_fx in openhero, and add viewer_fx to scripts/viewer-quick.sh."
    dependencies: []
    impact:
      compile_time: "high (cuts viewer_bodies source by 52 percent and stops viewer_talk rebuilds on FX edits)"
      frame_time: "none"
      load_time: "none"
      memory_ram: "none"
      memory_vram: "none"
    effort: medium
    risk: low_medium
    build_constraints:
      - "Add --config profile.release.package.viewer_fx.incremental=true to scripts/viewer-quick.sh."
      - "Use only existing workspace dependencies and Bevy features so copied target-box/release folders do not rebuild Bevy."
      - "Cap Cargo jobs to 9 threads and never enable AVX2."
    verification:
      - "Run scripts/viewer-quick.sh and confirm zero external crates recompile."
      - "Measure incremental rebuild time after touching crates/viewer_fx/src/fx/particle_sim.rs and confirm viewer_talk is not rebuilt."
      - "Run cargo test --release -p viewer_bodies -p viewer_fx -p openhero inside kjk-dev with CARGO_TARGET_DIR=target-box."
    decision: split_now
    source_crate: viewer_bodies
    current_metrics:
      files: 29
      loc: 39906
      recent_touches: 21
    proposed_crates:
      - name: viewer_fx
        moved_modules:
          - "src/fx/* (16 files)"
          - "src/fx_eval.rs"
          - "src/fx_budget.rs"
          - "src/fx_batches.rs"
          - "src/accum_trails.rs"
          - "src/distortion.rs"
          - "src/projectile_oracle.rs (optional to remove reverse refs)"
          - "src/blaster.rs (optional to remove reverse refs)"
        approx_loc: 19668
        internal_deps: [fmt_swtor, play, sim, swtor_prep, swtor_world, tor_vfs, tuning, viewer, viewer_bodies]
        external_deps: [bevy]
        viewer_quick_sh_entry: "--config profile.release.package.viewer_fx.incremental=true"
    coupling_blockers:
      - "The fx module references projectile_oracle 12 times, driven 10 times, blaster 6 times, SkinnedBody 3 times, and AnimationSet 3 times."
      - "The driven, blaster, and held_hits modules reference fx 10 times."
    dag_verification: "Placing FxCues and FxScripts event types in viewer_bodies (or viewer) and moving projectile_oracle.rs and blaster.rs into viewer_fx makes all edges point one way: openhero -> viewer_fx -> viewer_bodies -> viewer and openhero -> viewer_talk -> viewer_bodies -> viewer, with zero cycles."
    rollback_notes: "Revert the workspace Cargo.toml member entry, scripts/viewer-quick.sh line, and module moves in one git revert commit because no external crate features or save formats change."

  - id: SPLIT-02
    title: "Split openhero into openhero_state, viewer_flash, viewer_area, and viewer_combat"
    category: crate_split
    phase: P0
    priority: critical
    status: planned
    related_audit_ids: ["RW-08"]
    crates: [openhero, openhero_state, viewer_flash, viewer_area, viewer_combat]
    targets:
      - file: "crates/openhero/src/main.rs"
        lines: "1-949"
        symbols: ["Game", "PLAYER", "QuestIndex", "LoadoutRequest"]
      - file: "crates/openhero/src/flash/mod.rs"
        lines: "1-723"
        symbols: ["FlashHudPlugin", "FlashSet"]
      - file: "crates/viewer_area/src/area_stream.rs"
        lines: "1-9172"
        symbols: ["LoadingScreen", "stream_prop_chunks", "occlude", "track_npc_rooms"]
      - file: "crates/viewer_combat/src/combat_input.rs"
        lines: "1-7577"
        symbols: ["read_input", "menu_input", "QuestIndex"]
      - file: "crates/viewer_combat/src/armory.rs"
        lines: "1-6598"
        symbols: ["play_fx_sounds", "load_kit_sounds", "AcbBarkCache"]
      - file: "scripts/viewer-quick.sh"
        lines: "29-40"
        symbols: ["quick"]
    problem: "The openhero binary crate grew from 15,722 lines on December 14, 2026 to 85 files and 97,772 lines because gameplay, streaming, combat, and Flash HUD bridge modules were added inside openhero rather than as plugin crates. It is the single most-edited crate with 96 touches in the last 60 commits, so every small UI, combat, or area-streaming edit relinks and re-optimizes a 97.8k-line crate."
    proposed_change: "First extract shared game state resources (Game, PLAYER, QuestIndex, LoadoutRequest, LoadingScreen, and coordinate helpers) into a small openhero_state crate. Second move crates/openhero/src/flash/* (32 files, 27,497 lines) and hud_bridge.rs (1,655 lines) into viewer_flash. Third move area_stream.rs, area_exits.rs, area_triggers.rs, area_switch.rs, elevators.rs, pop.rs, grass.rs, and uploads.rs (16,579 lines) into viewer_area. Fourth move combat_input.rs, armory.rs, loot.rs, loot_tables.rs, target_ring.rs, and cast.rs (18,142 lines) into viewer_combat. Add all four new crates to scripts/viewer-quick.sh so openhero shrinks from 97,772 lines to roughly 31,500 lines."
    dependencies: []
    impact:
      compile_time: "high (shrinks openhero by 67 percent and isolates the 96-touch edit hot zone into four incremental crates)"
      frame_time: "none"
      load_time: "none"
      memory_ram: "none"
      memory_vram: "none"
    effort: medium_high
    risk: medium
    build_constraints:
      - "Add incremental=true lines for openhero_state, viewer_flash, viewer_area, and viewer_combat to scripts/viewer-quick.sh."
      - "Do not add new external dependencies or change Bevy features on any split crate."
      - "Land the split in four sequential commits (openhero_state, viewer_flash, viewer_area, viewer_combat) so each step builds and passes tests cleanly."
    verification:
      - "Run scripts/viewer-quick.sh after each of the four commits and confirm Bevy and Ruffle do not recompile."
      - "Measure incremental rebuild time when editing viewer_flash, viewer_area, and viewer_combat independently."
      - "Run cargo test --release -p openhero inside kjk-dev with CARGO_TARGET_DIR=target-box."
    decision: split_now
    source_crate: openhero
    current_metrics:
      files: 85
      loc: 97772
      recent_touches: 96
    proposed_crates:
      - name: openhero_state
        moved_modules:
          - "Shared Game, PLAYER, QuestIndex, LoadoutRequest, LoadingScreen, and to_bevy helpers extracted from src/main.rs and src/config.rs"
        approx_loc: 2000
        internal_deps: [fmt_swtor, input, play, sim, swtor_prep, swtor_world, tor_vfs, tuning, viewer]
        external_deps: [bevy, serde_json]
        viewer_quick_sh_entry: "--config profile.release.package.openhero_state.incremental=true"
      - name: viewer_flash
        moved_modules:
          - "src/flash/* (32 files)"
          - "src/hud_bridge.rs"
        approx_loc: 29152
        internal_deps: [flash_hud, fmt_swtor, input, openhero_state, play, sim, swtor_world, tor_vfs, viewer, viewer_hud]
        external_deps: [bevy, image, serde_json]
        viewer_quick_sh_entry: "--config profile.release.package.viewer_flash.incremental=true"
      - name: viewer_area
        moved_modules:
          - "src/area_stream.rs"
          - "src/area_exits.rs"
          - "src/area_triggers.rs"
          - "src/area_switch.rs"
          - "src/elevators.rs"
          - "src/pop.rs"
          - "src/grass.rs"
          - "src/uploads.rs"
        approx_loc: 16579
        internal_deps: [fmt_swtor, openhero_state, play, sim, swtor_world, tor_vfs, tuning, viewer, viewer_bodies, viewer_lighting]
        external_deps: [bevy]
        viewer_quick_sh_entry: "--config profile.release.package.viewer_area.incremental=true"
      - name: viewer_combat
        moved_modules:
          - "src/combat_input.rs"
          - "src/armory.rs"
          - "src/loot.rs"
          - "src/loot_tables.rs"
          - "src/target_ring.rs"
          - "src/cast.rs"
        approx_loc: 18142
        internal_deps: [fmt_swtor, input, openhero_state, play, sim, swtor_prep, swtor_world, tor_vfs, tuning, viewer, viewer_bodies, viewer_music]
        external_deps: [bevy]
        viewer_quick_sh_entry: "--config profile.release.package.viewer_combat.incremental=true"
    coupling_blockers:
      - "The flash/ directory (27,497 lines) has bidirectional references to crate::Game, crate::charselect, crate::story, crate::taxi, crate::config, crate::loot, crate::armory, crate::PLAYER, and crate::QuestIndex."
      - "The area_stream.rs, combat_input.rs, and armory.rs modules all mutate crate::Game and read crate::PLAYER directly."
    dag_verification: "Extracting shared resources and command events into openhero_state produces a strict acyclic graph: openhero -> {viewer_flash, viewer_area, viewer_combat} -> openhero_state -> viewer. No sibling crate depends on another sibling crate or back on openhero."
    rollback_notes: "Because each sub-crate extraction is an independent commit, any single crate can be folded back into openhero by reverting its commit and removing its line from scripts/viewer-quick.sh."

  - id: SPLIT-03
    title: "Staged split of swtor_world into swtor_world, swtor_combat_data, and swtor_story"
    category: crate_split
    phase: P2
    priority: high
    status: planned
    related_audit_ids: []
    crates: [swtor_world, swtor_combat_data, swtor_story, looktool, viewer_lighting, viewer_hud, viewer_music, viewer_bodies, viewer_talk, openhero, cli]
    targets:
      - file: "crates/swtor_world/src/lib.rs"
        lines: "1-77"
        symbols: ["swtor_world"]
      - file: "crates/swtor_physics/src/driver.rs"
        lines: "1-2157"
        symbols: ["driver"]
      - file: "crates/swtor_combat_data/src/fx.rs"
        lines: "1-4415"
        symbols: ["fx"]
      - file: "crates/swtor_story/src/quests.rs"
        lines: "1-4335"
        symbols: ["quests"]
      - file: "crates/swtor_story/src/cutscene.rs"
        lines: "1-4673"
        symbols: ["cutscene"]
    problem: "The swtor_world crate spans 103 files and 92,988 lines, is the second most-edited crate with 33 touches in 60 commits, and sits upstream of 9 downstream crates. It currently pulls both sim (22,475 lines) and physics (rapier3d) into crates such as looktool, viewer_lighting, viewer_hud, and viewer_music that only need areas, models, materials, or audio metadata."
    proposed_change: "Execute a staged split after SPLIT-01 and SPLIT-02 land. First decouple world_geo from char_anim_sfx and combat_sys, and move driver.rs (2,157 lines) and cloth.rs (594 lines) out of core swtor_world so swtor_world drops its sim and physics dependencies. Second extract swtor_combat_data (~20,400 lines covering abilities, actions, arsenal, auras, combat, combat_audio, conditions, encounter, loadout, classes, fx, effect_program, and appearance_script). Third extract swtor_story (~24,500 lines covering quests, quest_rewards, story, talk, cutscene, hydra, companions, companion_gear, crafting, item_catalog, save, mail, travel, taxi, patrols, pop, overlays, and camera_table)."
    dependencies: [SPLIT-01, SPLIT-02]
    impact:
      compile_time: "high (cuts swtor_world by 48 percent and removes sim and physics from 4 downstream crates)"
      frame_time: "none"
      load_time: "none"
      memory_ram: "none"
      memory_vram: "none"
    effort: high
    risk: medium_high
    build_constraints:
      - "Do not change rapier3d or Bevy feature flags when moving physics dependencies out of swtor_world."
      - "Update Cargo.toml imports across all 9 downstream crates in lockstep per stage."
      - "Cap compilation to 9 threads and avoid cold-building Bevy."
    verification:
      - "Verify cargo tree -p viewer_lighting and cargo tree -p looktool no longer include sim or rapier3d."
      - "Run cargo test --release -p swtor_world -p swtor_combat_data -p swtor_story -p openhero inside kjk-dev."
      - "Confirm scripts/viewer-quick.sh builds without recompiling external crates."
    decision: split_later
    source_crate: swtor_world
    current_metrics:
      files: 103
      loc: 92988
      recent_touches: 33
    proposed_crates:
      - name: swtor_combat_data
        moved_modules:
          - "src/abilities.rs"
          - "src/actions.rs"
          - "src/arsenal.rs"
          - "src/auras.rs"
          - "src/combat.rs"
          - "src/combat_audio.rs"
          - "src/conditions.rs"
          - "src/encounter.rs"
          - "src/loadout.rs"
          - "src/classes.rs"
          - "src/fx.rs"
          - "src/effect_program.rs"
          - "src/appearance_script.rs"
        approx_loc: 20400
        internal_deps: [fmt_swtor, play, sim, swtor_prep, swtor_world, tor_vfs, tuning]
        external_deps: []
        viewer_quick_sh_entry: "none (non-viewer crate; add incremental=true only if actively iterated in viewer-quick.sh)"
      - name: swtor_story
        moved_modules:
          - "src/quests.rs"
          - "src/quest_rewards.rs"
          - "src/story.rs"
          - "src/talk.rs"
          - "src/cutscene.rs"
          - "src/hydra.rs"
          - "src/companions.rs"
          - "src/companion_gear.rs"
          - "src/crafting.rs"
          - "src/item_catalog.rs"
          - "src/save.rs"
          - "src/mail.rs"
          - "src/travel.rs"
          - "src/taxi.rs"
          - "src/patrols.rs"
          - "src/pop.rs"
          - "src/overlays.rs"
          - "src/camera_table.rs"
        approx_loc: 24500
        internal_deps: [fmt_swtor, play, sim, swtor_combat_data, swtor_prep, swtor_world, tor_vfs]
        external_deps: []
        viewer_quick_sh_entry: "none (non-viewer crate; add incremental=true only if actively iterated in viewer-quick.sh)"
    coupling_blockers:
      - "The world_geo modules currently contain 4 references to char_anim_sfx and 2 references to combat_sys."
      - "The areas and lighting modules touch fx and materials directly."
      - "The driver.rs (2,157 lines) and cloth.rs (594 lines) modules are the only users of the physics crate inside swtor_world."
    dag_verification: "After decoupling world_geo and moving driver.rs and cloth.rs into a thin swtor_physics crate or viewer_bodies, the graph is strictly acyclic: swtor_story -> swtor_combat_data -> swtor_world -> {tor_vfs, fmt_swtor, swtor_prep, play, store}."
    rollback_notes: "Re-export moved modules from swtor_world during migration so downstream crates can revert imports in one commit if a stage stalls."

  - id: SPLIT-04
    title: "Extract viewer_shaders from viewer"
    category: crate_split
    phase: P3
    priority: low
    status: deferred
    related_audit_ids: ["RW-01"]
    crates: [viewer, viewer_shaders]
    targets:
      - file: "crates/viewer/src/lib.rs"
        lines: "1-200"
        symbols: ["viewer"]
      - file: "crates/viewer/src/swtor_lights.rs"
        lines: "1-299"
        symbols: ["GpuSwtorLocalLights"]
      - file: "scripts/viewer-quick.sh"
        lines: "29-40"
        symbols: ["quick"]
    problem: "The viewer crate contains 54 files and 22,310 lines, of which 31 files (~12,500 lines) are shader and material definitions that have near-zero coupling to the 18 core viewer files. Although cleanly separable, viewer had only 3 touches in the last 60 commits, so splitting it right now has lower return on investment than SPLIT-01 through SPLIT-03."
    proposed_change: "Defer until shader or material iteration frequency rises. When triggered, move the 31 shader and material modules into viewer_shaders, keep core viewer state and camera modules in viewer, and add viewer_shaders to scripts/viewer-quick.sh."
    dependencies: [SPLIT-01, SPLIT-02]
    impact:
      compile_time: "low (saves rebuilds on shader-only edits once viewer edit frequency increases)"
      frame_time: "none"
      load_time: "none"
      memory_ram: "none"
      memory_vram: "none"
    effort: low_medium
    risk: low
    build_constraints:
      - "Add --config profile.release.package.viewer_shaders.incremental=true to scripts/viewer-quick.sh."
      - "Preserve exact Bevy feature flags on viewer_shaders."
    verification:
      - "Run scripts/viewer-quick.sh and confirm external crates do not rebuild."
      - "Run cargo test --release -p openhero --test fx_shader_fresnel_parity."
    decision: split_later
    source_crate: viewer
    current_metrics:
      files: 54
      loc: 22310
      recent_touches: 3
    proposed_crates:
      - name: viewer_shaders
        moved_modules:
          - "31 shader and material modules under crates/viewer/src/"
        approx_loc: 12500
        internal_deps: [fmt_swtor, swtor_world, tuning]
        external_deps: [bevy]
        viewer_quick_sh_entry: "--config profile.release.package.viewer_shaders.incremental=true"
    coupling_blockers:
      - "Small coupling points exist on capped_anisotropy, MainCamera, state-to-materials, and model-to-vegetation or animated_uv."
    dag_verification: "Moving shared material configuration structs into viewer_shaders yields viewer -> viewer_shaders -> swtor_world with zero cycles."
    rollback_notes: "Revert the Cargo.toml workspace entry and fold the shader modules back into crates/viewer/src/."
```

## Keep Whole Crate Decisions

The remaining 18 workspace crates should stay whole. Each crate below is either stable with almost zero recent edits, a leaf binary with zero downstream dependents, tightly coupled around one core domain type, or already small and well-scoped.

```yaml
keep_whole_decisions:
  - id: KEEP-01
    title: "Keep fmt_swtor whole"
    category: crate_split
    phase: P3
    priority: low
    status: no_action
    related_audit_ids: []
    crates: [fmt_swtor]
    targets:
      - file: "crates/fmt_swtor/src/lib.rs"
        lines: "1-112"
        symbols: ["fmt_swtor"]
    problem: "The fmt_swtor crate has 68 files, 46,991 lines, and the highest transitive fan-in in the workspace at 13 dependents, which makes it look like a split candidate on paper."
    proposed_change: "Keep fmt_swtor as a single crate because it recorded only 1 commit touch in the last 60 commits and its format parsers are stable."
    dependencies: []
    impact:
      compile_time: "none (avoids unnecessary crate-boundary maintenance)"
      frame_time: "none"
      load_time: "none"
      memory_ram: "none"
      memory_vram: "none"
    effort: low
    risk: low
    build_constraints: ["No build script changes required."]
    verification: ["Re-evaluate only if fmt_swtor edit frequency exceeds 10 touches per 60 commits."]
    decision: keep_whole
    source_crate: fmt_swtor
    current_metrics: {files: 68, loc: 46991, recent_touches: 1}
    proposed_crates: []
    coupling_blockers: ["Shared binary parsing helpers and GOM field types span submodules."]
    dag_verification: "Leaf library at dependency depth 0 with zero internal dependencies."
    rollback_notes: "No change to roll back."

  - id: KEEP-02
    title: "Keep sim whole"
    category: crate_split
    phase: P3
    priority: low
    status: no_action
    related_audit_ids: []
    crates: [sim]
    targets:
      - file: "crates/sim/src/lib.rs"
        lines: "1-200"
        symbols: ["World"]
    problem: "The sim crate has 21 files, 22,475 lines, 10 transitive dependents, and 17 touches in the last 60 commits."
    proposed_change: "Keep sim as a single crate because 5,011 lines are #[cfg(test)] modules (tests.rs, aura_tests.rs, action_tests.rs) that are not compiled during cargo build, and World is tightly coupled across ai, aura, action, and resolve."
    dependencies: []
    impact:
      compile_time: "none (optionally move inline test modules into tests/ if test compile time grows)"
      frame_time: "none"
      load_time: "none"
      memory_ram: "none"
      memory_vram: "none"
    effort: low
    risk: low
    build_constraints: ["No build script changes required."]
    verification: ["Keep non-test source size under 25,000 lines."]
    decision: keep_whole
    source_crate: sim
    current_metrics: {files: 21, loc: 22475, recent_touches: 17}
    proposed_crates: []
    coupling_blockers: ["World methods cross-call ai, aura, action, and resolve directly."]
    dag_verification: "Depends only on swtor_prep and play at depth 2."
    rollback_notes: "No change to roll back."

  - id: KEEP-03
    title: "Keep flash_hud whole"
    category: crate_split
    phase: P3
    priority: low
    status: no_action
    related_audit_ids: []
    crates: [flash_hud]
    targets:
      - file: "crates/flash_hud/src/lib.rs"
        lines: "1-120"
        symbols: ["FlashHud"]
    problem: "The flash_hud crate has 39 files, 18,743 lines, and 10 touches in the last 60 commits."
    proposed_change: "Keep flash_hud whole because it is already isolated from Bevy and has only one downstream dependent (openhero, or viewer_flash after SPLIT-02)."
    dependencies: []
    impact: {compile_time: "none", frame_time: "none", load_time: "none", memory_ram: "none", memory_vram: "none"}
    effort: low
    risk: low
    build_constraints: ["Keep Ruffle dependencies isolated inside flash_hud."]
    verification: ["Confirm flash_hud never adds a dependency on bevy."]
    decision: keep_whole
    source_crate: flash_hud
    current_metrics: {files: 39, loc: 18743, recent_touches: 10}
    proposed_crates: []
    coupling_blockers: ["Bridge, GameData, and HudThread share Ruffle player state."]
    dag_verification: "Depends only on fmt_swtor, tor_vfs, input, and vendored Ruffle crates."
    rollback_notes: "No change to roll back."

  - id: KEEP-04
    title: "Keep cli whole"
    category: crate_split
    phase: P3
    priority: low
    status: no_action
    related_audit_ids: []
    crates: [cli]
    targets:
      - file: "crates/cli/src/main.rs"
        lines: "1-120"
        symbols: ["main"]
    problem: "The cli crate has 146 files and 25,496 lines, of which 124 files and 12,718 lines are standalone examples."
    proposed_change: "Keep cli whole because it is a leaf binary crate with zero downstream dependents and only 4 touches in the last 60 commits."
    dependencies: []
    impact: {compile_time: "none", frame_time: "none", load_time: "none", memory_ram: "none", memory_vram: "none"}
    effort: low
    risk: low
    build_constraints: ["Not built by scripts/viewer-quick.sh."]
    verification: ["Confirm no library crate depends on cli."]
    decision: keep_whole
    source_crate: cli
    current_metrics: {files: 146, loc: 25496, recent_touches: 4}
    proposed_crates: []
    coupling_blockers: []
    dag_verification: "Leaf binary with zero downstream dependents."
    rollback_notes: "No change to roll back."

  - id: KEEP-05
    title: "Keep looktool whole"
    category: crate_split
    phase: P3
    priority: low
    status: no_action
    related_audit_ids: []
    crates: [looktool]
    targets:
      - file: "crates/looktool/src/main.rs"
        lines: "1-120"
        symbols: ["main"]
    problem: "The looktool crate has 29 files and 18,050 lines."
    proposed_change: "Keep looktool whole because it is a standalone inspection binary with zero downstream dependents and 0 to 1 touches in the last 60 commits."
    dependencies: []
    impact: {compile_time: "none", frame_time: "none", load_time: "none", memory_ram: "none", memory_vram: "none"}
    effort: low
    risk: low
    build_constraints: ["Not built by scripts/viewer-quick.sh."]
    verification: ["Confirm no library crate depends on looktool."]
    decision: keep_whole
    source_crate: looktool
    current_metrics: {files: 29, loc: 18050, recent_touches: 0}
    proposed_crates: []
    coupling_blockers: []
    dag_verification: "Leaf binary with zero downstream dependents."
    rollback_notes: "No change to roll back."

  - id: KEEP-06
    title: "Keep physics whole"
    category: crate_split
    phase: P3
    priority: low
    status: no_action
    related_audit_ids: []
    crates: [physics]
    targets:
      - file: "crates/physics/src/lib.rs"
        lines: "1-9"
        symbols: ["physics"]
    problem: "The physics crate has 9 files and 6,735 lines wrapping rapier3d."
    proposed_change: "Keep physics whole because it is already small, focused, and had only 2 touches in 60 commits."
    dependencies: []
    impact: {compile_time: "none", frame_time: "none", load_time: "none", memory_ram: "none", memory_vram: "none"}
    effort: low
    risk: low
    build_constraints: ["Already listed with incremental=true in scripts/viewer-quick.sh."]
    verification: ["No action required."]
    decision: keep_whole
    source_crate: physics
    current_metrics: {files: 9, loc: 6735, recent_touches: 2}
    proposed_crates: []
    coupling_blockers: []
    dag_verification: "Leaf library with zero internal dependencies."
    rollback_notes: "No change to roll back."

  - id: KEEP-07
    title: "Keep tor_vfs whole"
    category: crate_split
    phase: P3
    priority: low
    status: no_action
    related_audit_ids: []
    crates: [tor_vfs]
    targets:
      - file: "crates/tor_vfs/src/lib.rs"
        lines: "1-100"
        symbols: ["Install"]
    problem: "The tor_vfs crate has 10 files and 5,319 lines."
    proposed_change: "Keep tor_vfs whole because it is compact, focused on archive reading, and had at most 1 touch in 60 commits."
    dependencies: []
    impact: {compile_time: "none", frame_time: "none", load_time: "none", memory_ram: "none", memory_vram: "none"}
    effort: low
    risk: low
    build_constraints: ["No build script changes required."]
    verification: ["No action required."]
    decision: keep_whole
    source_crate: tor_vfs
    current_metrics: {files: 10, loc: 5319, recent_touches: 1}
    proposed_crates: []
    coupling_blockers: []
    dag_verification: "Depends only on store."
    rollback_notes: "No change to roll back."

  - id: KEEP-08
    title: "Keep swtor_prep whole"
    category: crate_split
    phase: P3
    priority: low
    status: no_action
    related_audit_ids: []
    crates: [swtor_prep]
    targets:
      - file: "crates/swtor_prep/src/lib.rs"
        lines: "1-30"
        symbols: ["swtor_prep"]
    problem: "The swtor_prep crate has 8 files and 4,938 lines."
    proposed_change: "Keep swtor_prep whole because it is small and cleanly layered between fmt_swtor and sim."
    dependencies: []
    impact: {compile_time: "none", frame_time: "none", load_time: "none", memory_ram: "none", memory_vram: "none"}
    effort: low
    risk: low
    build_constraints: ["No build script changes required."]
    verification: ["No action required."]
    decision: keep_whole
    source_crate: swtor_prep
    current_metrics: {files: 8, loc: 4938, recent_touches: 1}
    proposed_crates: []
    coupling_blockers: []
    dag_verification: "Depends only on fmt_swtor."
    rollback_notes: "No change to roll back."

  - id: KEEP-09
    title: "Keep input whole"
    category: crate_split
    phase: P3
    priority: low
    status: no_action
    related_audit_ids: []
    crates: [input]
    targets:
      - file: "crates/input/src/lib.rs"
        lines: "1-100"
        symbols: ["input"]
    problem: "The input crate has 4 files and 4,461 lines."
    proposed_change: "Keep input whole because it is small, self-contained, and had only 3 touches in 60 commits."
    dependencies: []
    impact: {compile_time: "none", frame_time: "none", load_time: "none", memory_ram: "none", memory_vram: "none"}
    effort: low
    risk: low
    build_constraints: ["No build script changes required."]
    verification: ["No action required."]
    decision: keep_whole
    source_crate: input
    current_metrics: {files: 4, loc: 4461, recent_touches: 3}
    proposed_crates: []
    coupling_blockers: []
    dag_verification: "Leaf library with zero internal or external dependencies."
    rollback_notes: "No change to roll back."

  - id: KEEP-10
    title: "Keep viewer_lighting whole"
    category: crate_split
    phase: P3
    priority: low
    status: no_action
    related_audit_ids: []
    crates: [viewer_lighting]
    targets:
      - file: "crates/viewer_lighting/src/lib.rs"
        lines: "1-100"
        symbols: ["viewer_lighting"]
    problem: "The viewer_lighting crate has 2 files and 4,160 lines."
    proposed_change: "Keep viewer_lighting whole because it is already an isolated Bevy plugin crate with incremental compilation enabled."
    dependencies: []
    impact: {compile_time: "none", frame_time: "none", load_time: "none", memory_ram: "none", memory_vram: "none"}
    effort: low
    risk: low
    build_constraints: ["Already listed with incremental=true in scripts/viewer-quick.sh."]
    verification: ["No action required."]
    decision: keep_whole
    source_crate: viewer_lighting
    current_metrics: {files: 2, loc: 4160, recent_touches: 1}
    proposed_crates: []
    coupling_blockers: []
    dag_verification: "Depends only on swtor_world, tuning, viewer, and bevy."
    rollback_notes: "No change to roll back."

  - id: KEEP-11
    title: "Keep viewer_talk whole"
    category: crate_split
    phase: P3
    priority: low
    status: no_action
    related_audit_ids: []
    crates: [viewer_talk]
    targets:
      - file: "crates/viewer_talk/src/lib.rs"
        lines: "1-100"
        symbols: ["viewer_talk"]
    problem: "The viewer_talk crate has 1 file and 3,481 lines."
    proposed_change: "Keep viewer_talk whole because it is already a small, focused plugin crate whose rebuild pain is eliminated by SPLIT-01."
    dependencies: []
    impact: {compile_time: "none", frame_time: "none", load_time: "none", memory_ram: "none", memory_vram: "none"}
    effort: low
    risk: low
    build_constraints: ["Already listed with incremental=true in scripts/viewer-quick.sh."]
    verification: ["No action required."]
    decision: keep_whole
    source_crate: viewer_talk
    current_metrics: {files: 1, loc: 3481, recent_touches: 1}
    proposed_crates: []
    coupling_blockers: []
    dag_verification: "Depends on viewer_bodies and viewer_music with only openhero downstream."
    rollback_notes: "No change to roll back."

  - id: KEEP-12
    title: "Keep viewer_hud whole"
    category: crate_split
    phase: P3
    priority: low
    status: no_action
    related_audit_ids: []
    crates: [viewer_hud]
    targets:
      - file: "crates/viewer_hud/src/lib.rs"
        lines: "1-100"
        symbols: ["viewer_hud"]
    problem: "The viewer_hud crate has 8 files and 3,217 lines."
    proposed_change: "Keep viewer_hud whole because it is small and already isolated as its own plugin crate."
    dependencies: []
    impact: {compile_time: "none", frame_time: "none", load_time: "none", memory_ram: "none", memory_vram: "none"}
    effort: low
    risk: low
    build_constraints: ["Already listed with incremental=true in scripts/viewer-quick.sh."]
    verification: ["No action required."]
    decision: keep_whole
    source_crate: viewer_hud
    current_metrics: {files: 8, loc: 3217, recent_touches: 1}
    proposed_crates: []
    coupling_blockers: []
    dag_verification: "Depends only on fmt_swtor, swtor_world, tor_vfs, viewer, and bevy."
    rollback_notes: "No change to roll back."

  - id: KEEP-13
    title: "Keep play whole"
    category: crate_split
    phase: P3
    priority: low
    status: no_action
    related_audit_ids: []
    crates: [play]
    targets:
      - file: "crates/play/src/lib.rs"
        lines: "1-87"
        symbols: ["play"]
    problem: "The play crate has 11 files and 3,056 lines."
    proposed_change: "Keep play whole because it is a compact core vocabulary crate with zero internal dependencies."
    dependencies: []
    impact: {compile_time: "none", frame_time: "none", load_time: "none", memory_ram: "none", memory_vram: "none"}
    effort: low
    risk: low
    build_constraints: ["No build script changes required."]
    verification: ["No action required."]
    decision: keep_whole
    source_crate: play
    current_metrics: {files: 11, loc: 3056, recent_touches: 5}
    proposed_crates: []
    coupling_blockers: []
    dag_verification: "Leaf library with zero internal or external dependencies."
    rollback_notes: "No change to roll back."

  - id: KEEP-14
    title: "Keep console whole"
    category: crate_split
    phase: P3
    priority: low
    status: no_action
    related_audit_ids: []
    crates: [console]
    targets:
      - file: "crates/console/src/lib.rs"
        lines: "1-100"
        symbols: ["console"]
    problem: "The console crate has 5 files and 2,014 lines."
    proposed_change: "Keep console whole because it is already small and focused on debug console and capture plumbing."
    dependencies: []
    impact: {compile_time: "none", frame_time: "none", load_time: "none", memory_ram: "none", memory_vram: "none"}
    effort: low
    risk: low
    build_constraints: ["No build script changes required."]
    verification: ["No action required."]
    decision: keep_whole
    source_crate: console
    current_metrics: {files: 5, loc: 2014, recent_touches: 0}
    proposed_crates: []
    coupling_blockers: []
    dag_verification: "Depends only on movie, bevy, and serde_json."
    rollback_notes: "No change to roll back."

  - id: KEEP-15
    title: "Keep viewer_music whole"
    category: crate_split
    phase: P3
    priority: low
    status: no_action
    related_audit_ids: []
    crates: [viewer_music]
    targets:
      - file: "crates/viewer_music/src/lib.rs"
        lines: "1-100"
        symbols: ["viewer_music"]
    problem: "The viewer_music crate has 2 files and 1,081 lines."
    proposed_change: "Keep viewer_music whole because it is already a minimal plugin crate."
    dependencies: []
    impact: {compile_time: "none", frame_time: "none", load_time: "none", memory_ram: "none", memory_vram: "none"}
    effort: low
    risk: low
    build_constraints: ["Already listed with incremental=true in scripts/viewer-quick.sh."]
    verification: ["No action required."]
    decision: keep_whole
    source_crate: viewer_music
    current_metrics: {files: 2, loc: 1081, recent_touches: 0}
    proposed_crates: []
    coupling_blockers: []
    dag_verification: "Depends only on play, swtor_world, tuning, viewer, and bevy."
    rollback_notes: "No change to roll back."

  - id: KEEP-16
    title: "Keep tuning whole"
    category: crate_split
    phase: P3
    priority: low
    status: no_action
    related_audit_ids: []
    crates: [tuning]
    targets:
      - file: "crates/tuning/src/lib.rs"
        lines: "1-100"
        symbols: ["tuning"]
    problem: "The tuning crate has 2 files and 893 lines."
    proposed_change: "Keep tuning whole because it is a tiny configuration crate with zero internal or external dependencies."
    dependencies: []
    impact: {compile_time: "none", frame_time: "none", load_time: "none", memory_ram: "none", memory_vram: "none"}
    effort: low
    risk: low
    build_constraints: ["No build script changes required."]
    verification: ["No action required."]
    decision: keep_whole
    source_crate: tuning
    current_metrics: {files: 2, loc: 893, recent_touches: 0}
    proposed_crates: []
    coupling_blockers: []
    dag_verification: "Leaf library with zero dependencies."
    rollback_notes: "No change to roll back."

  - id: KEEP-17
    title: "Keep movie whole"
    category: crate_split
    phase: P3
    priority: low
    status: no_action
    related_audit_ids: []
    crates: [movie]
    targets:
      - file: "crates/movie/src/lib.rs"
        lines: "1-100"
        symbols: ["Movie"]
    problem: "The movie crate has 2 files and 626 lines."
    proposed_change: "Keep movie whole because it is a tiny standalone decoder library."
    dependencies: []
    impact: {compile_time: "none", frame_time: "none", load_time: "none", memory_ram: "none", memory_vram: "none"}
    effort: low
    risk: low
    build_constraints: ["No build script changes required."]
    verification: ["No action required."]
    decision: keep_whole
    source_crate: movie
    current_metrics: {files: 2, loc: 626, recent_touches: 0}
    proposed_crates: []
    coupling_blockers: []
    dag_verification: "Leaf library depending only on image."
    rollback_notes: "No change to roll back."

  - id: KEEP-18
    title: "Keep store whole"
    category: crate_split
    phase: P3
    priority: low
    status: no_action
    related_audit_ids: []
    crates: [store]
    targets:
      - file: "crates/store/src/lib.rs"
        lines: "1-100"
        symbols: ["store"]
    problem: "The store crate has 1 file and 562 lines."
    proposed_change: "Keep store whole because it is a single-file content-addressed cache primitive."
    dependencies: []
    impact: {compile_time: "none", frame_time: "none", load_time: "none", memory_ram: "none", memory_vram: "none"}
    effort: low
    risk: low
    build_constraints: ["No build script changes required."]
    verification: ["No action required."]
    decision: keep_whole
    source_crate: store
    current_metrics: {files: 1, loc: 562, recent_touches: 0}
    proposed_crates: []
    coupling_blockers: []
    dag_verification: "Leaf library depending only on blake3."
    rollback_notes: "No change to roll back."
```

## Bevy ECS and Frame Loop Optimizations

These four work packages remove unnecessary scheduler serialization, per-frame command-buffer churn, and redundant UI synchronization across `openhero`, `viewer_bodies`, `viewer_lighting`, and `viewer_hud`. All four are low-risk Phase `P0` improvements.

```yaml
ecs_packages:
  - id: ECS-01
    title: "Unchain independent systems and reduce exclusive resource locks"
    category: ecs
    phase: P0
    priority: high
    status: planned
    related_audit_ids: ["AV-05", "UI-15"]
    crates: [openhero, viewer_bodies, viewer_lighting, viewer]
    targets:
      - file: "crates/openhero/src/flash/mod.rs"
        lines: "645-663"
        symbols: ["FlashHudPlugin::build", "FlashSet"]
      - file: "crates/viewer_bodies/src/lib.rs"
        lines: "84-103"
        symbols: ["BodiesPlugin::build"]
      - file: "crates/openhero/src/main.rs"
        lines: "586-615"
        symbols: ["Stage::World"]
      - file: "crates/viewer/src/stages.rs"
        lines: "44-62"
        symbols: ["Stage"]
    problem: "FlashSet chains 15 independent sync, portrait, render, and dock systems sequentially via .chain(), while BodiesPlugin linearly chains 13 Stage::Animation systems and 9 PostUpdate FX systems. In addition, systems across Stage::Lighting, Stage::Hud, and Stage::Animation take ResMut<Game>, ResMut<Assets<StandardMaterial>>, ResMut<Assets<Image>>, or ResMut<Assets<AudioSource>> unconditionally, forcing Bevy to serialize stages that were designed to run in parallel."
    proposed_change: "Replace the flat .chain() in FlashSet and BodiesPlugin with explicit ordering edges only where true data dependencies exist. Split read-only checks from ResMut<Assets<Image>> writes in viewer_lighting::sync_swtor_local_lights so Bevy can run Stage::Lighting, Stage::Hud, and Stage::Animation concurrently."
    dependencies: []
    impact:
      compile_time: "none"
      frame_time: "medium (improves multi-core scaling across Update and PostUpdate)"
      load_time: "none"
      memory_ram: "none"
      memory_vram: "none"
    effort: low
    risk: low
    build_constraints:
      - "Build with scripts/viewer-quick.sh inside kjk-dev."
      - "If executed after SPLIT-01 or SPLIT-02, apply changes in viewer_fx and viewer_flash."
    verification:
      - "Run with OPENHERO_AMBIGUITY=1 and confirm zero new system-ordering ambiguities."
      - "Compare Update and PostUpdate wall time in a populated hub before and after the change."

  - id: ECS-02
    title: "Replace per-frame particle Commands insertions with direct query mutations"
    category: ecs
    phase: P0
    priority: high
    status: planned
    related_audit_ids: []
    crates: [viewer_bodies]
    targets:
      - file: "crates/viewer_fx/src/fx/particle_sim.rs"
        lines: "2195-2211"
        symbols: ["step_particle_systems"]
      - file: "crates/viewer_fx/src/fx/particle_sim.rs"
        lines: "2354-2392"
        symbols: ["upload_ribbon"]
    problem: "For every live child emitter particle, step_particle_systems calls commands.entity(*cnode).try_insert((Transform::from_translation(w_m), GlobalTransform::from_translation(w_m))) every frame instead of mutating a &mut Transform query. Similarly, upload_ribbon and cull branches queue commands.entity(...).try_insert(Visibility::...) instead of mutating &mut Visibility."
    proposed_change: "Pass mutable Transform and Visibility queries into step_particle_systems and upload_ribbon so existing child emitters and ribbons update in place without allocating per-particle command-buffer entries or triggering component insertion checks."
    dependencies: []
    impact:
      compile_time: "none"
      frame_time: "medium (cuts command-buffer overhead during heavy combat and AoE effects)"
      load_time: "none"
      memory_ram: "low (reduces per-frame command queue allocations)"
      memory_vram: "none"
    effort: low
    risk: low
    build_constraints:
      - "Build with scripts/viewer-quick.sh inside kjk-dev."
      - "If executed after SPLIT-01, edit crates/viewer_fx/src/fx/particle_sim.rs."
    verification:
      - "Benchmark step_particle_systems with at least 20 active ChildEmitter systems."
      - "Verify child emitter transforms and ribbon visibility update without Commands queue growth."

  - id: ECS-03
    title: "Narrow resource access in occlude and stream_prop_chunks"
    category: ecs
    phase: P0
    priority: medium
    status: planned
    related_audit_ids: []
    crates: [openhero]
    targets:
      - file: "crates/viewer_area/src/area_stream.rs"
        lines: "5666-5735"
        symbols: ["stream_prop_chunks"]
      - file: "crates/viewer_area/src/area_stream.rs"
        lines: "5777-5855"
        symbols: ["occlude"]
    problem: "Both stream_prop_chunks and occlude run in Stage::World and acquire ResMut<Assets<StandardMaterial>> and ResMut<Assets<Image>> unconditionally, and occlude acquires ResMut<Game> only to read game.menu.gameplay.prop_budget(). Even when camera_unchanged triggers an early return, Bevy treats these systems as exclusive writers and blocks parallel Stage::World systems."
    proposed_change: "Change mut game: ResMut<Game> in occlude to game: Res<Game>, and split deferred material and image decoding out of stream_prop_chunks and occlude into a dedicated system guarded by a run_if condition."
    dependencies: []
    impact:
      compile_time: "none"
      frame_time: "low_medium (unlocks Stage::World parallelism on steady-state frames)"
      load_time: "none"
      memory_ram: "none"
      memory_vram: "none"
    effort: low
    risk: low
    build_constraints:
      - "Build with scripts/viewer-quick.sh inside kjk-dev."
      - "If executed after SPLIT-02, edit crates/viewer_area/src/area_stream.rs."
    verification:
      - "Run with OPENHERO_AMBIGUITY=1 and confirm zero schedule conflicts."
      - "Run occlude_15000_props_chunk_stream_and_camera_pan_benchmark and inspect Stage::World frame timeline."

  - id: ECS-04
    title: "Skip fallback Bevy HUD rebuild when unchanged or covered by Flash Preferences"
    category: ecs
    phase: P0
    priority: medium
    status: planned
    related_audit_ids: ["AV-06", "OPT-03"]
    crates: [openhero, viewer_hud]
    targets:
      - file: "crates/openhero/src/hud_bridge.rs"
        lines: "1270-1325"
        symbols: ["hud"]
      - file: "crates/viewer_hud/src/apply.rs"
        lines: "13-120"
        symbols: ["apply"]
    problem: "The covered flag in hud_bridge::hud evaluates to false whenever g.flash_prefs_open is true or g.talk.is_some(), so build_hud and viewer_hud::apply run every frame and iterate all spawned Bevy UI entities even when the HUD Model has not changed."
    proposed_change: "Cache Local<Option<Model>> in hud_bridge::hud to skip viewer_hud::apply when the model is unchanged, and include g.flash_prefs_open in covered whenever the fallback Bevy menu is closed."
    dependencies: []
    impact:
      compile_time: "none"
      frame_time: "low_medium (eliminates per-frame Bevy UI traversal while Preferences or dialogue is open)"
      load_time: "none"
      memory_ram: "none"
      memory_vram: "none"
    effort: low
    risk: low
    build_constraints:
      - "Build with scripts/viewer-quick.sh inside kjk-dev."
      - "If executed after SPLIT-02, edit crates/openhero/src/hud_bridge.rs."
    verification:
      - "Measure hud system frame time while the Preferences window (F10) is open."
      - "Confirm fallback Bevy HUD still updates immediately when toggled back on."
```

## Rendering, Lighting, and VFX Optimizations

These four work packages address per-frame lighting iteration (`GPU-02` in `P0`), cross-emitter particle batching (`GPU-01` in `P2`), vegetation and NPC room-transition archetype churn (`GPU-03` in `P2`), and parallel skeletal posing (`GPU-04` in `P2`).

```yaml
rendering_packages:
  - id: GPU-02
    title: "Gate sync_swtor_local_lights rebuilds on camera movement or lamp changes"
    category: rendering
    phase: P0
    priority: high
    status: planned
    related_audit_ids: ["OPT-30"]
    crates: [viewer_lighting, viewer]
    targets:
      - file: "crates/viewer_lighting/src/lib.rs"
        lines: "2072-2195"
        symbols: ["sync_swtor_local_lights"]
      - file: "crates/viewer/src/swtor_lights.rs"
        lines: "89, 259-299"
        symbols: ["MAX_LOCAL_LIGHTS", "GpuSwtorLocalLights"]
    problem: "Although GpuSwtorLocalLights avoids storage-buffer resizing by using a fixed 1024-entry texture and diffing last_uploaded before copying bytes, sync_swtor_local_lights still clears and sorts spot_order, iterates every RoomLamp in the area, computes distances, and rebuilds gpu_lights on every frame even when the camera and lamps have not moved."
    proposed_change: "Gate the full lamp iteration and spotlight sort on camera movement exceeding a small threshold, Changed<RoomLamp>, Changed<FxAreaLamp>, Changed<GlobalTransform>, or RemovedComponents events."
    dependencies: []
    impact:
      compile_time: "none"
      frame_time: "medium (removes per-frame CPU light sorting in indoor areas with 500 or more lamps)"
      load_time: "none"
      memory_ram: "none"
      memory_vram: "none"
    effort: low
    risk: low
    build_constraints:
      - "Preserve the fixed 1024-entry texture layout in GpuSwtorLocalLights; do not reintroduce dynamic storage-buffer resizing."
      - "Build with scripts/viewer-quick.sh inside kjk-dev."
    verification:
      - "Benchmark sync_swtor_local_lights in an indoor area with 500 or more lamps while stationary versus moving."
      - "Confirm dynamic FxAreaLamp spawns still update lighting on the same frame."

  - id: GPU-01
    title: "Batch particle billboards across emitters and share model particle materials"
    category: rendering
    phase: P2
    priority: high
    status: planned
    related_audit_ids: ["RW-02"]
    crates: [viewer_bodies]
    targets:
      - file: "crates/viewer_fx/src/fx/particle_sim.rs"
        lines: "2172-2192"
        symbols: ["step_particle_systems"]
      - file: "crates/viewer_fx/src/fx/particle_sim.rs"
        lines: "2322-2392"
        symbols: ["upload_ribbon"]
    problem: "Each FxParticleSystem owns a dedicated Handle<Mesh> and entity and calls meshes.get_mut(handle) every frame, triggering Bevy AssetEvent::Modified, separate vertex uploads, and one draw call per emitter (such as 13 draw calls for Electrocute). Worse, ParticleKind::Model spawns a root and child Mesh3d entity per particle and clones a new StandardMaterial instance via materials.add(cloned) solely to animate base_color."
    proposed_change: "Batch billboard emitters sharing the same material and blend mode into pooled dynamic meshes or instanced vertex buffers. For ParticleKind::Model, share a single StandardMaterial per model and pass per-particle color tint through vertex colors or a custom instance attribute."
    dependencies: [SPLIT-01, ECS-02]
    impact:
      compile_time: "none"
      frame_time: "high (cuts draw calls and vertex uploads during multi-target AoE combat)"
      load_time: "none"
      memory_ram: "low"
      memory_vram: "medium (eliminates per-particle material bind-group churn)"
    effort: medium_high
    risk: medium
    build_constraints:
      - "Apply inside viewer_fx after SPLIT-01 lands."
      - "Audit 3 to 5 live abilities from .tor archives before handoff to verify spawn positions, velocities, scale, UV selection, and tint."
    verification:
      - "Compare viewer::drawn draw-call count and step_particle_systems CPU and GPU time across 5 simultaneous Force Storm or Electrocute casts."
      - "Run cargo test --release -p openhero --test fx_shader_fresnel_parity."

  - id: GPU-03
    title: "Eliminate vegetation shadow and NPC room-transition archetype churn"
    category: rendering
    phase: P2
    priority: medium
    status: planned
    related_audit_ids: []
    crates: [viewer, openhero]
    targets:
      - file: "crates/viewer/src/vegetation.rs"
        lines: "259-289"
        symbols: ["cull_distant_vegetation_shadows"]
      - file: "crates/viewer_area/src/area_stream.rs"
        lines: "6629-6700"
        symbols: ["track_npc_rooms"]
    problem: "cull_distant_vegetation_shadows inserts and removes (NotShadowCaster, FoliageShadowCulled) across vegetation entities when the camera crosses the 140 to 150 meter boundary, causing ECS archetype migrations. Every 0.25 seconds, track_npc_rooms removes and re-inserts RebuildMaterial and MeshMaterial3d on every descendant mesh of an NPC that changed rooms, triggering material re-upgrades and bind-group churn."
    proposed_change: "Pre-cache upgraded material handles keyed by (SourceMaterial, RoomLighting) so track_npc_rooms swaps MeshMaterial3d directly without a RebuildMaterial round-trip, and replace vegetation shadow component add/remove churn with a stable distance-gated shadow toggle or chunk-level visibility range."
    dependencies: [SPLIT-02]
    impact:
      compile_time: "none"
      frame_time: "low_medium (removes frame hitches on room crossings and 150 meter foliage boundaries)"
      load_time: "none"
      memory_ram: "low"
      memory_vram: "low"
    effort: medium
    risk: low_medium
    build_constraints:
      - "Build with scripts/viewer-quick.sh inside kjk-dev."
      - "If executed after SPLIT-02, edit crates/viewer_area/src/area_stream.rs."
    verification:
      - "Profile frame-time spikes while walking an NPC squad across a room boundary."
      - "Profile frame-time spikes while panning across the 150 meter vegetation shadow threshold."

  - id: GPU-04
    title: "Parallelize animate_skinned_bodies clip evaluation and local pose finishing"
    category: rendering
    phase: P2
    priority: high
    status: planned
    related_audit_ids: ["RW-07"]
    crates: [viewer_bodies]
    targets:
      - file: "crates/viewer_bodies/src/lib.rs"
        lines: "6057-7120"
        symbols: ["animate_skinned_bodies"]
    problem: "animate_skinned_bodies runs single-threaded inside Stage::Animation, evaluating animation clips, inverse kinematics, cloth constraints, and finish_local_pose_into sequentially for every visible body. When 30 or more NPCs and players are visible in a hub, this loop becomes a primary CPU bottleneck."
    proposed_change: "Pre-resolve any missing clips into ClipBank before the main loop so ClipBank is read-only, then run clip evaluation and finish_local_pose_into in parallel using par_iter_mut over SkinnedBody and Driven entities with thread-local PoseScratch buffers."
    dependencies: [SPLIT-01]
    impact:
      compile_time: "none"
      frame_time: "high (scales skeletal posing across worker threads with 30 or more visible characters)"
      load_time: "none"
      memory_ram: "low"
      memory_vram: "none"
    effort: medium_high
    risk: medium
    build_constraints:
      - "Build with scripts/viewer-quick.sh inside kjk-dev."
      - "Preserve deterministic pose evaluation and ragdoll cleanup invariants from OH-03."
    verification:
      - "Benchmark animate_skinned_bodies with 50 active visible SkinnedBody entities in a hub."
      - "Run cargo test --release -p viewer_bodies -p openhero inside kjk-dev."
```

## Flash and Ruffle HUD Optimizations

These four work packages consolidate the highest-impact open performance items from `docs/FLASH-RUFFLE-RELIABILITY-AND-OPTIMIZATION-AUDIT.md` into three Phase `P1` packages (`HUD-01`, `HUD-02`, `HUD-03`) and one deeper Phase `P2` renderer package (`HUD-04`).

```yaml
flash_hud_packages:
  - id: HUD-01
    title: "Remove Flash HUD MSAA, PostUpdate wait, render cap bypass, and CPU minimap redraw"
    category: flash_hud
    phase: P1
    priority: high
    status: planned
    related_audit_ids: ["RP-01", "RP-03", "RP-04", "RP-08", "UI-14"]
    crates: [flash_hud, openhero]
    targets:
      - file: "crates/flash_hud/src/lib.rs"
        lines: "1-200"
        symbols: ["hud_quality"]
      - file: "crates/openhero/src/flash/render.rs"
        lines: "631-690"
        symbols: ["show_nameplates", "request_frame"]
      - file: "crates/flash_hud/src/thread.rs"
        lines: "365, 463, 1381"
        symbols: ["active_render"]
      - file: "crates/openhero/src/flash/panels_sync.rs"
        lines: "1272-1320"
        symbols: ["render_minimap"]
      - file: "crates/openhero/src/flash/maps.rs"
        lines: "553-600"
        symbols: ["render_minimap"]
    problem: "Four Flash rendering bottlenecks currently cost multiple milliseconds per frame. Default StageQuality::High forces full-window 4x MSAA resolves on dirty frames, show_nameplates blocks PostUpdate on a Condvar for up to 6 ms, request_frame wakes the HUD thread every Bevy frame and bypasses the 30 Hz render cap while active_render is true, and render_minimap redraws all 65,536 pixels on the CPU when only player facing changes."
    proposed_change: "Lower the default Flash stage MSAA or enable cacheAsBitmap on static panels (RP-01), replace the synchronous 6 ms PostUpdate Condvar wait with non-blocking latest-frame presentation (RP-03), restore the 30 Hz render cap for non-discrete updates (RP-04), and rotate the player facing arrow in Flash or on the GPU instead of redrawing 65,536 minimap pixels on the CPU (RP-08)."
    dependencies: [SPLIT-02]
    impact:
      compile_time: "none"
      frame_time: "high (eliminates up to 6 ms main-thread stalls and reduces GPU HUD resolve cost)"
      load_time: "none"
      memory_ram: "none"
      memory_vram: "medium (reduces MSAA render-target footprint)"
    effort: medium
    risk: low_medium
    build_constraints:
      - "Apply openhero/src/flash edits inside viewer_flash after SPLIT-02 lands."
      - "Do not alter Ruffle workspace features in Cargo.toml."
    verification:
      - "Record median and 99th-percentile frame times with nameplates and minimap visible while rotating the camera."
      - "Confirm zero PostUpdate Condvar stalls in OPENHERO_FRAME_LOG."

  - id: HUD-02
    title: "Eliminate per-tick AVM1 allocations, double stage walks, and bridge mutex cloning"
    category: flash_hud
    phase: P1
    priority: high
    status: planned
    related_audit_ids: ["AV-01", "AV-02", "AV-03", "BR-01", "BR-02", "BR-04", "UI-05", "UI-06"]
    crates: [flash_hud, openhero, third_party_ruffle]
    targets:
      - file: "third_party/ruffle/core/src/external.rs"
        lines: "3706, 3830"
        symbols: ["inject_game_options_save_buttons"]
      - file: "crates/flash_hud/src/lib.rs"
        lines: "738, 761"
        symbols: ["fix_stretched_edit_texts", "prefs_dock_state"]
      - file: "crates/flash_hud/src/ext/gets_item.rs"
        lines: "122-160"
        symbols: ["gets_item"]
      - file: "crates/flash_hud/src/ext/gets_ability.rs"
        lines: "58-100"
        symbols: ["gets_ability"]
      - file: "crates/openhero/src/hud_bridge.rs"
        lines: "278-799"
        symbols: ["flash_feed"]
      - file: "crates/openhero/src/flash/sync.rs"
        lines: "878-940"
        symbols: ["sync_nameplates"]
    problem: "On every Ready tick, inject_game_options_save_buttons allocates an Avm1Activation and 8 AvmStrings, fix_stretched_edit_texts walks the entire stage and allocates a Vec per container in both advance() and render_*(), and prefs_dock_state runs on every pointer_moved event. On the bridge side, ExternalInterface queries lock and deep-clone GameData before matching the method name, and flash_feed plus sync_nameplates allocate every frame even when world state is unchanged."
    proposed_change: "Run inject_game_options_save_buttons only once per preferences window mount (AV-01), run fix_stretched_edit_texts once per dirty layout pass without per-container Vec allocations (AV-02), throttle prefs_dock_state to dock-drag events (AV-03), dispatch ExternalInterface method names before borrowing GameData without cloning (BR-01/BR-02), and skip or reuse buffers in flash_feed and sync_nameplates when world state is unchanged (BR-04)."
    dependencies: [SPLIT-02]
    impact:
      compile_time: "none"
      frame_time: "high (cuts HUD thread CPU time and main-thread sync allocations)"
      load_time: "none"
      memory_ram: "medium (stops steady per-frame heap churn)"
      memory_vram: "none"
    effort: medium
    risk: low_medium
    build_constraints:
      - "Build with scripts/viewer-quick.sh inside kjk-dev; changes to third_party/ruffle/core will recompile ruffle_core once."
    verification:
      - "Profile HUD thread tick duration and allocator churn during idle hub standing and mouse movement."
      - "Confirm Preferences save buttons, text field scaling, tooltips, and nameplates behave identically."

  - id: HUD-03
    title: "Share tor_vfs Install and SwfFontCache with Flash HUD and coalesce input"
    category: flash_hud
    phase: P1
    priority: high
    status: planned
    related_audit_ids: ["AS-01", "AS-02", "IN-01", "IN-02"]
    crates: [flash_hud, openhero, viewer]
    targets:
      - file: "crates/openhero/src/flash/render.rs"
        lines: "374-410"
        symbols: ["start"]
      - file: "crates/flash_hud/src/thread.rs"
        lines: "304, 1146"
        symbols: ["HudThread", "Mouse::Move"]
      - file: "crates/flash_hud/src/lib.rs"
        lines: "2038-2080"
        symbols: ["swtor_fonts"]
      - file: "crates/openhero/src/flash/input.rs"
        lines: "362-410"
        symbols: ["hits_stage"]
    problem: "The Flash HUD thread opens a duplicate tor_vfs::Install costing 60 to 80 MB of RAM instead of reusing viewer::SharedInstall, and parses swtor_fonts.gfx multiple times. Meanwhile, queued Mouse::Move events are not coalesced on the HUD thread, and hits_stage() blocks the Bevy main thread for up to 2 ms on every mouse click."
    proposed_change: "Pass viewer::SharedInstall (Arc<Install>) into HudThread (AS-01), cache parsed swtor_fonts.gfx data in a shared SwfFontCache (AS-02), coalesce consecutive Mouse::Move events before stepping Ruffle (IN-01), and maintain a lock-free or cached hit-test snapshot so clicks do not synchronously block the Bevy main thread (IN-02)."
    dependencies: [SPLIT-02]
    impact:
      compile_time: "none"
      frame_time: "medium (removes 2 ms click stalls and redundant mouse-move processing)"
      load_time: "medium (avoids duplicate archive open and repeated font parsing)"
      memory_ram: "high (saves 60 to 80 MB RAM from duplicate tor_vfs::Install)"
      memory_vram: "none"
    effort: medium
    risk: low_medium
    build_constraints:
      - "Build with scripts/viewer-quick.sh inside kjk-dev."
    verification:
      - "Measure process RSS before and after startup and confirm 60 to 80 MB reduction."
      - "Verify mouse clicks over HUD panels and 3D world never leak through or stall the main thread."

  - id: HUD-04
    title: "Add dirty-rectangle damage tracking to Ruffle WGPU stage rendering"
    category: flash_hud
    phase: P2
    priority: high
    status: planned
    related_audit_ids: ["RP-02"]
    crates: [third_party_ruffle, flash_hud]
    targets:
      - file: "third_party/ruffle/core/src/player.rs"
        lines: "2121-2180"
        symbols: ["render"]
      - file: "third_party/ruffle/render/wgpu/src/backend.rs"
        lines: "1-200"
        symbols: ["WgpuRenderBackend"]
    problem: "Whenever needs_render is true, Ruffle redraws the entire Flash stage across all 42 or more sub-movies with zero dirty-rectangle or damage-region tracking. A single blinking cursor, cooldown sweep, or chat message therefore re-rasterizes the full HUD."
    proposed_change: "Track dirty bounding boxes across modified display objects in ruffle_core and pass scissor or damage regions to WgpuRenderBackend so unchanged HUD panels skip re-rasterization."
    dependencies: [HUD-01, HUD-02]
    impact:
      compile_time: "none"
      frame_time: "high (cuts HUD GPU fill-rate and draw submission on partial updates)"
      load_time: "none"
      memory_ram: "none"
      memory_vram: "low"
    effort: high
    risk: medium_high
    build_constraints:
      - "Keep changes strictly scoped to third_party/ruffle without altering Cargo workspace features."
    verification:
      - "Compare Ruffle WGPU render pass time during active cooldown ticks and minimap updates."
      - "Verify no visual clipping or stale trails appear when dragging HUD windows."
```

## Audio and Dialogue Optimizations

Background `ww2ogg` decoding is already active in `viewer_music::step_music`, `viewer_talk` voice playback, and `ui_sound::start_decode`. These three Phase `P1` work packages close the remaining synchronous decode hitches in combat barks and ability kits and cap unbounded audio asset retention across area transitions.

```yaml
audio_packages:
  - id: AUD-01
    title: "Offload AcbBarkCache combat bark decoding to AsyncComputeTaskPool"
    category: audio
    phase: P1
    priority: high
    status: planned
    related_audit_ids: ["OPT-05"]
    crates: [openhero, fmt_swtor]
    targets:
      - file: "crates/viewer_combat/src/armory.rs"
        lines: "2415-2451"
        symbols: ["AcbBarkCache::resolve"]
      - file: "crates/viewer_combat/src/armory.rs"
        lines: "3092-3120"
        symbols: ["play_fx_sounds"]
    problem: "On the first combat bark for any NPC voice_set, AcbBarkCache::resolve synchronously reads the .acb bundle from tor_vfs::Install, parses OwnedAcbBarkTable, and calls fmt_swtor::wwise::to_ogg(wem) for all 8 CombatBarkKind categories on the main thread during Update, causing a 10 to 50 ms frame hitch."
    proposed_change: "Queue uncached voice_set .acb reads and wwise::to_ogg conversions onto AsyncComputeTaskPool (following the existing PendingFxSound pattern) or preload active area voice sets during start_pending_sounds, and insert finished AudioSource handles asynchronously."
    dependencies: [IO-06]
    impact:
      compile_time: "none"
      frame_time: "high (eliminates 10 to 50 ms first-combat engagement hitches)"
      load_time: "none"
      memory_ram: "none"
      memory_vram: "none"
    effort: low
    risk: low
    build_constraints:
      - "If executed after SPLIT-02, edit crates/viewer_combat/src/armory.rs."
    verification:
      - "Measure play_fx_sounds frame time on the first aggro and pain bark in a freshly loaded area."
      - "Confirm combat barks play cleanly once the background decode completes."

  - id: AUD-02
    title: "Offload synchronous load_kit_sounds ability decoding to AsyncComputeTaskPool"
    category: audio
    phase: P1
    priority: high
    status: planned
    related_audit_ids: ["OPT-04", "OPT-05"]
    crates: [openhero, viewer_music]
    targets:
      - file: "crates/viewer_combat/src/armory.rs"
        lines: "3689-3730"
        symbols: ["load_kit_sounds"]
      - file: "crates/viewer_combat/src/armory.rs"
        lines: "3864, 4451, 5267"
        symbols: ["arm_area_enemies", "spawn_enemy", "swap_loadout"]
    problem: "When arming area enemies, spawning enemies or companions, or swapping loadouts, load_kit_sounds synchronously calls banks.ogg(install, s) on the main thread for every uncached SoundRef in the kit, running ww2ogg and Vorbis reconstruction inside Update."
    proposed_change: "Replace synchronous banks.ogg calls in load_kit_sounds with a non-blocking queue on AsyncComputeTaskPool that decodes uncached SoundRef entries in parallel and inserts Handle<AudioSource> entries into AbilitySounds when ready."
    dependencies: [IO-06]
    impact:
      compile_time: "none"
      frame_time: "high (eliminates hitches on enemy spawn, companion summon, and loadout swap)"
      load_time: "low_medium"
      memory_ram: "none"
      memory_vram: "none"
    effort: low_medium
    risk: low
    build_constraints:
      - "If executed after SPLIT-02, edit crates/viewer_combat/src/armory.rs."
    verification:
      - "Measure arm_area_enemies, spawn_enemy, and swap_loadout frame spikes with a cold AbilitySounds cache."
      - "Confirm ability sound effects resolve and play at the expected combat lifecycle phases."

  - id: AUD-03
    title: "Bound audio asset caches across area transitions and offload talk bank indexing"
    category: audio
    phase: P1
    priority: medium
    status: planned
    related_audit_ids: ["OPT-05"]
    crates: [viewer_music, viewer_talk, openhero]
    targets:
      - file: "crates/viewer_music/src/sfx.rs"
        lines: "84-96"
        symbols: ["AbilitySounds"]
      - file: "crates/openhero/src/ui_sound.rs"
        lines: "384-550"
        symbols: ["UiSounds"]
      - file: "crates/viewer_combat/src/armory.rs"
        lines: "2384-2451"
        symbols: ["AcbBarkCache"]
      - file: "crates/viewer_talk/src/lib.rs"
        lines: "764-790"
        symbols: ["bank_index"]
    problem: "Unlike MusicPlayer::insert_cache (which caps cached tracks at 16), AbilitySounds.files, UiSounds.by_event, and AcbBarkCache.sets never evict Handle<AudioSource> entries across area transitions or long sessions. Additionally, viewer_talk runs fmt_swtor::acb::read(bank) synchronously on the main thread when switching conversation banks."
    proposed_change: "Add LRU eviction or area-transition clearing for non-core AbilitySounds.files and AcbBarkCache.sets, cap UiSounds growth, and build viewer_talk bank_index off-thread during conversation preload."
    dependencies: [AUD-01, AUD-02]
    impact:
      compile_time: "none"
      frame_time: "low (removes minor hitch on conversation bank switch)"
      load_time: "none"
      memory_ram: "medium (prevents unbounded AudioSource growth across multi-area sessions)"
      memory_vram: "none"
    effort: low
    risk: low
    build_constraints:
      - "Build with scripts/viewer-quick.sh inside kjk-dev."
    verification:
      - "Track Assets<AudioSource>::len() and resident RSS across 3 or more area transitions."
      - "Verify conversation bank switches do not stall the main thread."
```

## Asset I/O, Archive Lookup, and World Loading Optimizations

These seven work packages cut startup time, area-load time, archive memory overhead, and audio decode latency across `tor_vfs`, `swtor_world`, `fmt_swtor`, and `movie`. Three low-risk quick wins (`IO-01`, `IO-03`, `IO-05`) run in Phase `P0`, three medium-effort wins (`IO-02`, `IO-04`, `IO-06`) run in Phase `P1`, and memory-mapped cutscene playback (`IO-07`) runs in Phase `P2`.

```yaml
io_loading_packages:
  - id: IO-01
    title: "Remove per-line Vec allocation and pre-reserve hash names in tor_vfs"
    category: io_loading
    phase: P0
    priority: medium
    status: planned
    related_audit_ids: ["RW-10", "OPT-22"]
    crates: [tor_vfs]
    targets:
      - file: "crates/tor_vfs/src/lib.rs"
        lines: "781-793"
        symbols: ["Install::load_names"]
    problem: "Install::load_names splits every hash-dictionary line via line.split('#').collect::<Vec<_>>().as_slice(), allocating a temporary Vec and a String per line across roughly 800,000 entries without pre-reserving self.names."
    proposed_change: "Parse each line with splitn or a direct iterator, pre-reserve self.names from the estimated line count, and store Box<str> keys instead of String."
    dependencies: []
    impact:
      compile_time: "none"
      frame_time: "none"
      load_time: "medium (speeds up hash dictionary loading at startup)"
      memory_ram: "medium (eliminates excess String capacity across 800,000 entries)"
      memory_vram: "none"
    effort: low
    risk: low
    build_constraints: ["Run cargo test --release -p tor_vfs with memory and timeout bounds."]
    verification:
      - "Time Install::load_names on the full hash list before and after."
      - "Measure RSS delta and verify identical hash-to-name lookup results."

  - id: IO-03
    title: "Filter archive entries before sorting and check BKHD magic in SoundBanks"
    category: io_loading
    phase: P0
    priority: high
    status: planned
    related_audit_ids: ["OPT-04"]
    crates: [swtor_world, tor_vfs]
    targets:
      - file: "crates/swtor_world/src/sfx.rs"
        lines: "217-297"
        symbols: ["SoundBanks::load_from_install"]
    problem: "SoundBanks::load_from_install calls install.sweep_order(), which sorts all ~800,000 archive entries before filtering down to sound bank archives, and calls read_hash_prefix(hash, 16) for media banks, which bypasses tor_vfs's 4-byte kinds cache and inflates non-BKHD entries."
    proposed_change: "Filter install.iter() by sound archive flags first, sort only that small filtered slice, and verify the 4-byte BKHD magic header before performing any 16-byte prefix read."
    dependencies: []
    impact:
      compile_time: "none"
      frame_time: "none"
      load_time: "high (avoids sorting 800,000 entries and inflating non-bank files on startup)"
      memory_ram: "low"
      memory_vram: "none"
    effort: low
    risk: low
    build_constraints: ["Run cargo test --release -p swtor_world inside kjk-dev."]
    verification:
      - "Time SoundBanks::load_from_install on the live game install."
      - "Assert identical event_count() and media_hashes.len() before and after."

  - id: IO-05
    title: "Reuse ParsedArea in cutscene and lighting loaders"
    category: io_loading
    phase: P0
    priority: medium
    status: planned
    related_audit_ids: ["OPT-13", "OPT-14"]
    crates: [swtor_world]
    targets:
      - file: "crates/swtor_story/src/cutscene.rs"
        lines: "69-85"
        symbols: ["area_stages"]
      - file: "crates/swtor_world/src/lighting.rs"
        lines: "2093-2100, 2158-2215"
        symbols: ["sky_anchor", "of_area", "room_profile"]
    problem: "cutscene::area_stages and lighting::{sky_anchor, of_area, room_profile} sequentially re-read and re-parse area.dat and every room .dat file from disk even though ParsedArea already parsed those files during area load."
    proposed_change: "Add *_from(parsed: &ParsedArea) entry points for area_stages, sky_anchor, of_area, and room_profile and route area loading through the already-parsed ParsedArea."
    dependencies: []
    impact:
      compile_time: "none"
      frame_time: "none"
      load_time: "medium (eliminates redundant area and room .dat decompression and parsing)"
      memory_ram: "low"
      memory_vram: "none"
    effort: low
    risk: low
    build_constraints: ["Keep existing convenience wrappers delegating to *_from so CLI tools do not break."]
    verification:
      - "Time multi-room area loads on Tython and Corellia before and after."
      - "Verify identical stage anchors, sky anchors, and room lighting profiles."

  - id: IO-02
    title: "Compact tor_vfs Located struct and add allocation-free read_hash_magic"
    category: io_loading
    phase: P1
    priority: medium
    status: planned
    related_audit_ids: ["RW-10", "OPT-22"]
    crates: [tor_vfs]
    targets:
      - file: "crates/tor_vfs/src/lib.rs"
        lines: "31-35, 863-882"
        symbols: ["Located", "Install::read_hash_prefix"]
      - file: "crates/tor_vfs/src/myp.rs"
        lines: "99-120"
        symbols: ["Entry"]
    problem: "Located consumes 48 bytes per entry across ~800,000 archive entries because it stores archive: usize and embeds an Entry that duplicates the u64 map key hash. In addition, read_hash_prefix locks self.kinds twice and allocates a 4-byte Vec<u8> via Cow::Owned on every cache hit."
    proposed_change: "Shrink archive to u16, remove the duplicated u64 hash field from Located, and add a value-returning read_hash_magic(hash) -> Option<[u8; 4]> method that acquires the kinds lock once with zero heap allocation."
    dependencies: [IO-01]
    impact:
      compile_time: "none"
      frame_time: "none"
      load_time: "medium (removes lock and allocation churn during archive sweeps)"
      memory_ram: "medium (saves 12 to 16 MB of resident RAM per Install)"
      memory_vram: "none"
    effort: low_medium
    risk: low
    build_constraints: ["Run cargo test --release -p tor_vfs -p swtor_world inside kjk-dev."]
    verification:
      - "Assert reduced std::mem::size_of::<Located>() in a unit test."
      - "Time multi-threaded sweep_order() and read_hash_magic() lookups on the live install."

  - id: IO-04
    title: "Deduplicate strings in PrototypeCatalog::build"
    category: io_loading
    phase: P1
    priority: high
    status: planned
    related_audit_ids: ["RW-05", "OPT-15", "OPT-19"]
    crates: [swtor_world]
    targets:
      - file: "crates/swtor_world/src/catalog.rs"
        lines: "58-68, 398-420"
        symbols: ["PrototypeCatalog", "PrototypeCatalog::build"]
    problem: "PrototypeCatalog::build allocates two extra Strings per catalog entry (to_ascii_lowercase() plus clone()) into sorted_names: Vec<(String, String, NameTarget)> on top of the strings already stored in by_name and bucket_names."
    proposed_change: "Store shared Arc<str> handles or indices into a single contiguous string arena and sort with eq_ignore_ascii_case / cmp_ignore_ascii_case rather than duplicating lowercased String copies."
    dependencies: []
    impact:
      compile_time: "none"
      frame_time: "none"
      load_time: "high (cuts PrototypeCatalog::build allocation and copy time)"
      memory_ram: "high (removes two duplicate String allocations per prototype entry)"
      memory_vram: "none"
    effort: medium
    risk: low_medium
    build_constraints: ["Run cargo test --release -p swtor_world inside kjk-dev."]
    verification:
      - "Measure PrototypeCatalog::with_abilities build time and RSS delta on the live install."
      - "Run all swtor_world catalog unit tests."

  - id: IO-06
    title: "Cache CodebookLibrary in fmt_swtor::wwise::to_ogg"
    category: io_loading
    phase: P1
    priority: high
    status: planned
    related_audit_ids: ["OPT-26"]
    crates: [fmt_swtor]
    targets:
      - file: "crates/fmt_swtor/src/wwise.rs"
        lines: "139-165"
        symbols: ["to_ogg"]
    problem: "fmt_swtor::wwise::to_ogg rebuilds CodebookLibrary::aotuv_codebooks() (and default_codebooks() on fallback) from static bytes on every single .wem audio decode, wasting CPU on every music track, dialogue line, combat bark, and ability sound."
    proposed_change: "Cache the parsed aotuv and default CodebookLibrary instances in OnceLock statics (or a lightweight wrapper around ww2ogg) and borrow them during every to_ogg call."
    dependencies: []
    impact:
      compile_time: "none"
      frame_time: "medium (reduces background and fallback audio decode latency)"
      load_time: "high (accelerates bulk audio decoding during startup and area loads)"
      memory_ram: "low"
      memory_vram: "none"
    effort: medium
    risk: low
    build_constraints: ["Do not fork or change external crate features unless required to borrow CodebookLibrary."]
    verification:
      - "Benchmark wwise::to_ogg across 100 live .wem files before and after."
      - "Confirm byte-identical Ogg Vorbis output on test fixtures."

  - id: IO-07
    title: "Use memory-mapped backing for movie::Movie playback"
    category: io_loading
    phase: P2
    priority: medium
    status: planned
    related_audit_ids: ["RW-09"]
    crates: [movie, console]
    targets:
      - file: "crates/movie/src/lib.rs"
        lines: "49-135"
        symbols: ["Movie", "Movie::decode"]
    problem: "Movie holds the entire transcoded OHMOVIE1 file (all JPEG frames and audio data) in a single heap-allocated bytes: Vec<u8>, spiking resident RAM during pre-rendered cutscenes."
    proposed_change: "Support memmap2::Mmap or generic AsRef<[u8]> backing in Movie::open so frames and audio chunks page in on demand from disk instead of copying the whole movie into heap memory."
    dependencies: []
    impact:
      compile_time: "none"
      frame_time: "none"
      load_time: "medium (instant Movie::open without full-file fs::read)"
      memory_ram: "high (avoids holding full cutscene videos in heap RAM)"
      memory_vram: "none"
    effort: low_medium
    risk: low
    build_constraints: ["memmap2 is already a workspace dependency in Cargo.toml."]
    verification:
      - "Compare RSS and open latency of Movie::open (mmap) versus fs::read plus Movie::decode on a live cutscene movie."
```

## Simulation, Combat, and AI Optimizations

These two work packages remove per-tick heap allocations and redundant spatial-grid work in `sim` and `swtor_prep`.

```yaml
simulation_packages:
  - id: SIM-02
    title: "Add allocation-free advance_into methods to Caster and Buffs"
    category: simulation
    phase: P0
    priority: medium
    status: planned
    related_audit_ids: ["OPT-32"]
    crates: [swtor_prep, sim]
    targets:
      - file: "crates/swtor_prep/src/combat.rs"
        lines: "347-349, 668-672"
        symbols: ["Caster::advance", "Buffs::advance"]
      - file: "crates/sim/src/lib.rs"
        lines: "1761-1790"
        symbols: ["World::step"]
    problem: "Caster::advance and Buffs::advance allocate a fresh Vec on the heap for every active caster or expired buff on every simulation tick inside World::step."
    proposed_change: "Add Caster::advance_into(&mut self, now, &mut Vec<_>) and Buffs::advance_into(&mut self, now, &mut Vec<_>) that append into reusable buffers stored on WorldScratch, keeping the existing advance wrappers for callers that prefer owned vectors."
    dependencies: []
    impact:
      compile_time: "none"
      frame_time: "low_medium (eliminates per-tick combat Vec allocations)"
      load_time: "none"
      memory_ram: "low"
      memory_vram: "none"
    effort: low
    risk: low
    build_constraints: ["Run cargo test --release -p swtor_prep -p sim."]
    verification:
      - "Run cargo test --release -p swtor_prep -p sim."
      - "Benchmark World::step with active casters and buffs and confirm zero advance Vec allocations."

  - id: SIM-01
    title: "Optimize AggroGrid rebuild, fast-path few opponents, and reuse tier_candidates"
    category: simulation
    phase: P1
    priority: high
    status: planned
    related_audit_ids: ["OPT-32"]
    crates: [sim]
    targets:
      - file: "crates/sim/src/ai.rs"
        lines: "371-432"
        symbols: ["AggroGrid::rebuild"]
      - file: "crates/sim/src/ai.rs"
        lines: "450-494, 556-600"
        symbols: ["turn"]
      - file: "crates/sim/src/ai.rs"
        lines: "896-920"
        symbols: ["tier_candidates"]
    problem: "AggroGrid::rebuild reinserts every alive unit into a HashMap<(i32, i32), u32> on every simulation tick, and ai::turn probes 9 to 25 grid cells even when has_friendly_brain is false and only 1 player and 1 companion exist. In addition, turn computes w.speed_of(me.id) before checking whether movement is needed and allocates tier_candidates: Vec<(AbilityId, u32)> on the heap on every ability selection."
    proposed_change: "Add a direct-scan fast path when opposing unit count is small (avoiding 9 to 25 grid probes when has_friendly_brain is false), defer w.speed_of(me.id) until movement is required, and move tier_candidates onto WorldScratch."
    dependencies: [SIM-02]
    impact:
      compile_time: "none"
      frame_time: "high (cuts World::step CPU time in populated areas with 300 or more NPCs)"
      load_time: "none"
      memory_ram: "low"
      memory_vram: "none"
    effort: low_medium
    risk: low
    build_constraints: ["Run cargo test --release -p sim."]
    verification:
      - "Benchmark World::step with 300 or more NPCs before and after."
      - "Run cargo test --release -p sim and confirm identical AI targeting and ability selection."
```

## Parsing and Data Representation Optimizations

This Phase `P2` work package targets the largest remaining parser allocation and static-mesh memory waste in `fmt_swtor`.

```yaml
parsing_memory_packages:
  - id: PARSE-01
    title: "Add cursor-based GOM field lookup and split static vs. skinned GR2 vertices"
    category: parsing_memory
    phase: P2
    priority: high
    status: planned
    related_audit_ids: ["RW-05", "OPT-21", "OPT-23"]
    crates: [fmt_swtor, swtor_world, viewer]
    targets:
      - file: "crates/fmt_swtor/src/gom/fields.rs"
        lines: "33-63"
        symbols: ["Value", "Field", "Fields", "decode"]
      - file: "crates/fmt_swtor/src/gr2/mod.rs"
        lines: "108-125"
        symbols: ["Vertex"]
    problem: "gom::fields::decode allocates the entire recursive Fields AST even when callers only need 1 or 2 field IDs during catalog or spawner scans. Meanwhile, gr2::Vertex is 80 bytes per vertex for every mesh including static environment props, wasting bone indices, blend weights, and unused UV sets inside Placed::model."
    proposed_change: "Add a zero-AST cursor visitor gom::fields::find_fields that scans encoded records and decodes only requested field IDs, and split gr2::Vertex into a compact StaticVertex layout for unskinned meshes alongside the full SkinnedVertex layout for characters and animated rigs."
    dependencies: [IO-04]
    impact:
      compile_time: "none"
      frame_time: "none"
      load_time: "high (speeds up GOM catalog and spawner lookups)"
      memory_ram: "high (cuts static prop vertex RAM footprint by roughly half)"
      memory_vram: "medium (smaller vertex buffers for static props)"
    effort: medium_high
    risk: medium
    build_constraints:
      - "Run cargo test --release -p fmt_swtor -p swtor_world -p openhero inside kjk-dev."
      - "Do not change external crate dependencies."
    verification:
      - "Measure Placed::model RAM footprint and spawner or NPC catalog lookup time on Corellia."
      - "Verify static and skinned meshes render with identical normals, tangents, and UVs."
```

## Phased Execution Schedule

The schedule below orders all 29 actionable work packages into four phases (`P0` through `P3`) with explicit dependency edges and parallelizable tracks so multiple agents or worktrees can execute non-overlapping packages concurrently without merge conflicts.

```yaml
execution_schedule:
  phases:
    - phase: P0
      name: "Quick Wins and Immediate Crate Splits"
      goal: "Cut edit-compile-link times on openhero and viewer_bodies first while landing low-risk ECS, lighting, loading, and simulation wins."
      packages: [SPLIT-01, SPLIT-02, ECS-01, ECS-02, ECS-03, ECS-04, GPU-02, IO-01, IO-03, IO-05, SIM-02]
      parallel_tracks:
        - track: P0-crate-splits
          packages: [SPLIT-01, SPLIT-02]
          note: "SPLIT-01 (viewer_bodies) and SPLIT-02 (openhero) touch disjoint crates and can run in parallel, updating scripts/viewer-quick.sh cleanly."
        - track: P0-runtime-ecs-lighting
          packages: [ECS-01, ECS-02, ECS-03, ECS-04, GPU-02]
          note: "Land either immediately before SPLIT-01/SPLIT-02 or right after them to avoid file-move conflicts."
        - track: P0-core-io-sim
          packages: [IO-01, IO-03, IO-05, SIM-02]
          note: "Touches only tor_vfs, swtor_world, swtor_prep, and sim; completely independent of viewer crate splits."
    - phase: P1
      name: "High-Impact Runtime, HUD, Audio, and Loading Fixes"
      goal: "Eliminate main-thread audio decode hitches, Flash HUD stalls and duplicate archive RAM, AI grid hotspots, and catalog string duplication."
      packages: [HUD-01, HUD-02, HUD-03, AUD-01, AUD-02, AUD-03, IO-02, IO-04, IO-06, SIM-01]
      parallel_tracks:
        - track: P1-flash-hud
          packages: [HUD-01, HUD-02, HUD-03]
          note: "Runs inside viewer_flash, flash_hud, and third_party/ruffle after SPLIT-02."
        - track: P1-audio-pipeline
          packages: [IO-06, AUD-01, AUD-02, AUD-03]
          note: "Land IO-06 (CodebookLibrary cache) first, then offload combat barks and kit sounds in parallel, followed by AUD-03 cache eviction."
        - track: P1-core-io-sim
          packages: [IO-02, IO-04, SIM-01]
          note: "Touches tor_vfs, swtor_world/catalog.rs, and sim/ai.rs with zero overlap with HUD or audio tracks."
    - phase: P2
      name: "Staged swtor_world Split and Deeper Engine Refactors"
      goal: "Split swtor_world cleanly into three crates and execute higher-effort particle batching, parallel skinning, Ruffle dirty rects, mmap movies, and compact GR2/GOM parsing."
      packages: [SPLIT-03, GPU-01, GPU-03, GPU-04, HUD-04, IO-07, PARSE-01]
      parallel_tracks:
        - track: P2-world-split
          packages: [SPLIT-03]
          note: "Coordinate across downstream crates once P1 swtor_world edits have landed."
        - track: P2-render-fx
          packages: [GPU-01, GPU-03, GPU-04]
          note: "Runs inside viewer_fx, viewer_bodies, viewer, and viewer_area."
        - track: P2-hud-and-parsing
          packages: [HUD-04, IO-07, PARSE-01]
          note: "Independent refactors in third_party/ruffle, movie, and fmt_swtor."
    - phase: P3
      name: "Deferred and Optional Refactors"
      goal: "Keep low-ROI splits deferred until edit frequency justifies the extra crate boundary."
      packages: [SPLIT-04]
      parallel_tracks:
        - track: P3-optional-splits
          packages: [SPLIT-04]
          note: "Trigger only if crates/viewer shader edit frequency increases significantly."
  dependency_edges:
    - {package: SPLIT-03, depends_on: [SPLIT-01, SPLIT-02]}
    - {package: SPLIT-04, depends_on: [SPLIT-01, SPLIT-02]}
    - {package: GPU-01, depends_on: [SPLIT-01, ECS-02]}
    - {package: GPU-03, depends_on: [SPLIT-02]}
    - {package: GPU-04, depends_on: [SPLIT-01]}
    - {package: HUD-01, depends_on: [SPLIT-02]}
    - {package: HUD-02, depends_on: [SPLIT-02]}
    - {package: HUD-03, depends_on: [SPLIT-02]}
    - {package: HUD-04, depends_on: [HUD-01, HUD-02]}
    - {package: AUD-01, depends_on: [IO-06]}
    - {package: AUD-02, depends_on: [IO-06]}
    - {package: AUD-03, depends_on: [AUD-01, AUD-02]}
    - {package: IO-02, depends_on: [IO-01]}
    - {package: SIM-01, depends_on: [SIM-02]}
    - {package: PARSE-01, depends_on: [IO-04]}
```
