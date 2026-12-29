# OpenHero optimization and issue plan

> This is a plan of 2026-12-21, not the current state, and its `status` fields were not updated. The code now has the changes of `OH-02` and `OH-03`. `OH-10` is partly done: the viewer loads its sound banks from the open archives. `OH-16` is partly done: the check script runs every step, but its list of left-out crates lacks the newer viewer crates. The other items were not checked. Source paths were updated after crates were split. Line numbers are from the review date. See [STATUS.md](STATUS.md) for the project today.

## Context

The main OpenHero checkout was reviewed at commit `a72d64c` on December 21, 2026. The earlier performance plan was already implemented by commit `6093536`. The review found that some of those optimizations do not take effect, and that some of them introduced visible faults. It also found faults in the newly merged combat animation code.

This file is the deliverable. It is written for another person or agent to carry out later. The session that wrote it changes no code.

The review only read code. No build, test or game run was made, so no speed gain has been measured. Each work item states whether its cause is confirmed by reading the code or still needs checking.

The JSON block below is the plan. Paths are relative to the repository root. Line numbers are approximate, so find code by symbol name.

## Plan data

```json
{
  "schema_version": "1.0.0",
  "title": "OpenHero optimization and issue plan",
  "baseline": {
    "repository": ".",
    "branch": "main",
    "commit": "a72d64c",
    "reviewed_on": "2026-12-21",
    "method": "Code reading only. Nothing was built, run or measured."
  },
  "enums": {
    "evidence": {
      "confirmed": "The cause was read directly in the code.",
      "plausible": "The code suggests the fault. Prove it before changing code."
    },
    "severity": ["high", "medium", "low"],
    "status": ["pending", "in_progress", "done", "dropped"]
  },
  "gates": [
    {
      "id": "G1",
      "title": "Checkout choice",
      "rule": "Ask the user whether to use a new worktree before the first code change. A new worktree is recommended because another session has uncommitted wardrobe work in the main checkout. Do not edit, stash or revert that work."
    },
    {
      "id": "G2",
      "title": "Wardrobe file overlap",
      "rule": "crates/viewer_bodies/src/lib.rs has uncommitted wardrobe changes in the main checkout. Items that list G2 need a separate worktree, or must wait until that work is committed."
    },
    {
      "id": "G3",
      "title": "Seeded build folder",
      "rule": "Before the first build in a new worktree, run: mkdir -p target-box && cp -a \"../OpenHero-p5/target-box/release\" target-box/. Stop any build or test that starts compiling Bevy, wgpu or another outside crate, and ask the user. Never run cargo clean."
    },
    {
      "id": "G4",
      "title": "Visual confirmation",
      "rule": "The user checks visual results personally. Hand over a build with the item's user_checks list."
    },
    {
      "id": "G5",
      "title": "Commit size",
      "rule": "Make one commit per work item. Merge or push only when the user asks."
    }
  ],
  "commands": {
    "build": "scripts/viewer-quick.sh",
    "test_template": "distrobox enter kjk-dev -- env CARGO_TARGET_DIR=target-box systemd-run --user --scope -p MemoryMax=8G -p CPUQuota=900% cargo test --release -p <crate>",
    "test_note": "Test one crate at a time. If systemd-run is not available inside the container, wrap the distrobox command from the host instead. Test builds of viewer crates may have no cache, so apply G3.",
    "frame_log": "Set OPENHERO_FPS_LOG=1 when running the game.",
    "ambiguity_log": "Set OPENHERO_AMBIGUITY=1 when running the game."
  },
  "phases": [
    {"id": "P0", "title": "Baseline and test repair", "items": ["OH-01", "OH-02"]},
    {"id": "P1", "title": "Visible faults", "items": ["OH-03", "OH-04", "OH-05", "OH-06", "OH-07"]},
    {"id": "P2", "title": "Optimizations that do not take effect", "items": ["OH-08", "OH-09", "OH-10", "OH-11"]},
    {"id": "P3", "title": "Suspected faults", "items": ["OH-12", "OH-13", "OH-14", "OH-15"]},
    {"id": "P4", "title": "Repository checks", "items": ["OH-16"]}
  ],
  "work_items": [
    {
      "id": "OH-01",
      "title": "Performance baseline",
      "status": "pending", "severity": "high", "evidence": "confirmed",
      "categories": ["measurement"],
      "depends_on": [], "gates": ["G1", "G3"],
      "files": [{"path": "crates/openhero/src/perf.rs", "symbols": ["fps_log_enabled", "record_frame_times"]}],
      "root_cause": "No finding in this plan has been measured.",
      "change": [
        "Change no code.",
        "Record frame times on the unmodified build in three scenes: a busy outdoor area with grass, an indoor area with many lamps, and a fight with at least 10 characters.",
        "Record three runs of each scene, with the same camera position and graphics settings. Note the median and the 99th percentile frame time.",
        "Record frame times without OPENHERO_FPS_LOG, because its markers change how systems are scheduled. Set OPENHERO_FRAME_LOG to an output file path instead."
      ],
      "acceptance": ["The nine results are saved where OH-08 to OH-11 can compare against them."]
    },
    {
      "id": "OH-02",
      "title": "Effect shader test repair",
      "status": "pending", "severity": "medium", "evidence": "confirmed",
      "evidence_note": "The missing import was read in the code. The failure itself comes from a project note and was not rerun.",
      "categories": ["test"],
      "depends_on": [], "gates": ["G1", "G3"],
      "files": [
        {"path": "crates/openhero/tests/fx_shader_fresnel_parity.rs", "symbols": ["register_pbr_stubs", "viewer_fx_wgsl_shaders_compile_and_validate"]},
        {"path": "crates/viewer/src/swtor_tex.wgsl", "symbols": ["tex_sample"]}
      ],
      "root_cause": "animated_uv.wgsl imports viewer::swtor_tex, and the test never registers that module.",
      "change": ["Register the real swtor_tex.wgsl source in the test's shader cache. Do not replace it with a stub."],
      "acceptance": ["viewer_fx_wgsl_shaders_compile_and_validate passes."],
      "tests": ["cargo test -p openhero --test fx_shader_fresnel_parity"]
    },
    {
      "id": "OH-03",
      "title": "Ragdoll cleanup",
      "status": "pending", "severity": "high", "evidence": "confirmed",
      "categories": ["bug", "memory", "cpu"],
      "depends_on": [], "gates": ["G1", "G2", "G3", "G4"],
      "files": [
        {"path": "crates/viewer_bodies/src/driven.rs", "symbols": ["DefeatRagdolls", "spawn_for_defeat", "remove", "step_world"]},
        {"path": "crates/viewer_bodies/src/lib.rs", "symbols": ["animate_skinned_bodies"]},
        {"path": "crates/physics/src/ragdoll/world.rs", "symbols": ["add_ground_patch", "add_faces", "level_colliders", "remove"]}
      ],
      "root_cause": "Ragdolls are removed only when an existing body is revived or stops being a ragdoll. Nothing removes them when the body despawns or the area changes. Every death also adds a 16 m wide ground patch that is never removed. A later death near an old patch at another height can land on that invisible floor.",
      "change": [
        "Add a World method that removes the ground patch for a key. It must remove the collider, its level_colliders entry and its faces entry.",
        "Store the ground key in ActiveRagdoll, and remove the patch in DefeatRagdolls::remove.",
        "Stop one body from standing on another body's patch. Filter contacts by owner, or share one patch between deaths at the same height.",
        "Remove ragdolls whose unit no longer has a body, once per frame, before step_world.",
        "Clear every ragdoll and patch when the area changes. Keep the cached templates."
      ],
      "acceptance": [
        "A test spawns and removes 100 ragdolls, and the collider count returns to its starting value.",
        "A test shows that a second ragdoll is not held up by a removed patch 1 m above its floor.",
        "A test shows that a despawned body leaves no active ragdoll."
      ],
      "tests": ["cargo test -p physics", "cargo test -p viewer_bodies"],
      "user_checks": ["Defeat enemies on stairs or a slope. Each body should rest on the real ground.", "Defeat an enemy, change area, and defeat another. The second body should fall normally."]
    },
    {
      "id": "OH-04",
      "title": "Combat head turning",
      "status": "pending", "severity": "medium", "evidence": "confirmed",
      "categories": ["bug", "animation"],
      "depends_on": ["OH-03"], "gates": ["G1", "G2", "G3", "G4"],
      "files": [{"path": "crates/viewer_bodies/src/lib.rs", "symbols": ["animate_skinned_bodies", "look_at_yaw", "look_at_pitch", "has_look_at"]}],
      "root_cause": "Two easing steps write the same head angles every frame. For a computer-controlled fighter, the first step pulls the head to zero with a 0.18 second time constant. The second step pulls it to the target with a 0.14 second time constant. By calculation, the head settles at about 59% of the intended angle at 60 frames per second.",
      "change": [
        "Choose one wanted angle per frame, then ease once.",
        "Use this priority: the cutscene or explicit look target, then the player's target, then the combat target, then zero.",
        "Compute has_look_at after that single easing step."
      ],
      "acceptance": ["A test runs 2 simulated seconds with a fixed combat target, and the head reaches at least 98% of the clamped angle.", "Cutscene head turning keeps its existing results."],
      "tests": ["cargo test -p viewer_bodies"],
      "user_checks": ["Watch an enemy that is fighting someone to its side. Its head should face that target."]
    },
    {
      "id": "OH-05",
      "title": "Stance change blending",
      "status": "pending", "severity": "medium", "evidence": "confirmed",
      "categories": ["bug", "animation"],
      "depends_on": [], "gates": ["G1", "G2", "G3", "G4"],
      "files": [
        {"path": "crates/viewer_bodies/src/driven.rs", "symbols": ["Driven::step", "Driven::apply", "has_active_layers", "last", "fade"]},
        {"path": "crates/viewer_bodies/src/lib.rs", "symbols": ["animate_skinned_bodies", "pose_blended_local_into"]}
      ],
      "root_cause": "The blend starts from the pose saved by Driven::apply. That function does not run while a body only idles or walks. The saved pose is then old or missing, so the body jumps when its stance changes.",
      "change": [
        "When step detects a stance change and apply did not run on the previous frame, sample the old stance's movement pose at the body's previous weights and phase. Use that pose as the blend source.",
        "Do not save a pose every frame, because that would undo the idle optimization."
      ],
      "acceptance": ["A test idles for 2 seconds, changes stance, and finds that the first blended pose matches the last idle pose.", "Idle bodies with no active layers still use the shared pose cache."],
      "tests": ["cargo test -p viewer_bodies"],
      "user_checks": ["Stand idle, then enter combat. The body should move smoothly into its combat stance."]
    },
    {
      "id": "OH-06",
      "title": "Grass detail changes",
      "status": "pending", "severity": "medium", "evidence": "confirmed",
      "categories": ["bug", "gpu"],
      "depends_on": [], "gates": ["G1", "G3", "G4"],
      "files": [{"path": "crates/viewer_area/src/grass.rs", "symbols": ["stream", "StreamScratch", "GrassField", "build_chunk"]}],
      "root_cause": "A distant grass chunk uses 2 cards per blade, and a near chunk uses 3. When the camera approaches, the 2-card chunk is removed before its replacement is built, which leaves a bare patch. A near chunk also never returns to 2 cards when it becomes distant.",
      "change": [
        "Keep the old chunk loaded while its replacement builds. Despawn the old entities in the same frame that the new ones are spawned.",
        "Give replacement builds a place in the queue after missing chunks, within the existing IN_FLIGHT and STARTS_PER_FRAME limits.",
        "Rebuild a 3-card chunk with 2 cards when it passes 55% of the grass distance. Keep the existing upgrade point of 45%, so a chunk does not switch back and forth.",
        "Drop a finished replacement if the chunk has left the grass distance."
      ],
      "acceptance": ["A test moves the camera across the upgrade distance, and the chunk always has entities.", "A test moves the camera away, and the chunk returns to 2 cards."],
      "tests": ["cargo test -p openhero grass"],
      "user_checks": ["Run through a grassy field. No patch of grass should vanish and return."]
    },
    {
      "id": "OH-07",
      "title": "Particle effect visibility",
      "status": "pending", "severity": "medium", "evidence": "confirmed",
      "categories": ["bug", "vfx"],
      "depends_on": [], "gates": ["G1", "G3", "G4"],
      "files": [{"path": "crates/viewer_fx/src/fx/particle_sim.rs", "symbols": ["step_particle_systems", "can_cull_draw", "draw_culled", "max_distance_from_camera"]}],
      "root_cause": "An effect with no authored distance limit is hidden beyond 140 m, a value that does not come from the game data. The off-screen test uses a fixed 18 m sphere around the emitter. Long trails and wide effects can therefore vanish while they are still in view.",
      "change": [
        "Apply a distance limit only when the effect has an authored max_distance_from_camera.",
        "Build the off-screen bounds from the live particles and trail points, including particle size.",
        "First check whether draw or draw_trails advances simulation state. If either does, move that state change into the step that always runs."
      ],
      "acceptance": [
        "Tests cover a trail whose emitter is off screen but whose points are visible, an effect at 200 m with no authored limit, and an effect with an authored limit.",
        "Three to five real abilities are traced through the compiled engine. Every expected effect spawns and is drawn at the right time."
      ],
      "tests": ["cargo test -p viewer_bodies"],
      "user_checks": ["Look at large distant effects, such as smoke columns.", "Turn the camera while a long trail crosses the edge of the screen."]
    },
    {
      "id": "OH-08",
      "title": "Parallel frame stages",
      "status": "pending", "severity": "high", "evidence": "confirmed",
      "categories": ["cpu", "scheduling"],
      "depends_on": ["OH-01"], "gates": ["G1", "G3", "G4"],
      "files": [
        {"path": "crates/openhero/src/main.rs", "symbols": ["stage_mark_world", "stage_mark_light", "stage_mark_hud", "stage_mark_anim", "stage_mark_audio"]},
        {"path": "crates/viewer/src/stages.rs", "symbols": ["StagesPlugin", "Stage"]},
        {"path": "crates/openhero/src/perf.rs", "symbols": ["fps_log_enabled", "StageTimings"]}
      ],
      "root_cause": "The stages were changed to let lighting, the HUD and animation run at the same time. The timing markers are always registered with before and after rules that force the old order. Bevy keeps those rules even when a marker's run condition is false.",
      "change": [
        "First run with OPENHERO_AMBIGUITY=1 and the markers removed. List every reported pair of systems across the three stages.",
        "Add an explicit order for each pair whose order changes the result.",
        "Then register the stage markers only when fps_log_enabled() is true at startup.",
        "Correct the comments in stages.rs, and state that the frame log forces the stages into order."
      ],
      "acceptance": [
        "No unexplained cross-stage pair remains in the ambiguity log.",
        "The median and 99th percentile frame times are no worse than the OH-01 baseline in all three scenes.",
        "If there is no measurable gain, keep the fixed order and correct the comments instead."
      ],
      "risk": "This makes the stages truly parallel for the first time, so hidden ordering faults may appear.",
      "user_checks": ["Play for 10 minutes with fights, conversations and an area change. Look for flicker, late HUD updates or wrong lighting."]
    },
    {
      "id": "OH-09",
      "title": "Local light shadow lookup",
      "status": "pending", "severity": "medium", "evidence": "confirmed",
      "categories": ["gpu"],
      "depends_on": ["OH-01"], "gates": ["G1", "G3"],
      "files": [
        {"path": "crates/viewer_lighting/src/lib.rs", "symbols": ["sync_swtor_local_lights", "n_point_lights"]},
        {"path": "crates/viewer/src/swtor_char_lighting.wgsl", "symbols": ["swtor_fetch_local_shadow", "swtor_listed_light"]},
        {"path": "crates/viewer/src/swtor_lights.rs", "symbols": ["GpuSwtorLocalLight"]}
      ],
      "root_cause": "The game guesses each light's index in Bevy's light list. Its guess counts all lights and sorts them by main-world entity. Bevy counts only visible lights, and sorts them by type, shadow use and render entity. The shader detects a wrong guess and falls back to the slower search, so the picture stays correct but the shortcut often fails.",
      "change": [
        "Count how often the shortcut succeeds in the OH-01 indoor scene.",
        "If it often fails, write the index in the render world after Bevy prepares its lights, from GlobalClusterableObjectMeta.entity_to_index.",
        "If that map cannot be reached without a Bevy change, remove the shortcut and its data. Do not patch Bevy.",
        "Keep the position check and the fallback search."
      ],
      "acceptance": ["The shortcut succeeds for every visible lamp that casts a shadow, or the shortcut is gone.", "Shadows look the same as before."],
      "tests": ["cargo test -p viewer_lighting"]
    },
    {
      "id": "OH-10",
      "title": "Shared archives for sound banks",
      "status": "pending", "severity": "medium", "evidence": "confirmed",
      "categories": ["loading", "memory"],
      "depends_on": ["OH-01"], "gates": ["G1", "G3"],
      "files": [
        {"path": "crates/swtor_world/src/sfx.rs", "symbols": ["SoundBanks::load", "SoundBanks::load_from_install", "merge_logic"]},
        {"path": "crates/openhero/src/ui_sound.rs", "symbols": ["SoundBanks::load"]},
        {"path": "crates/viewer_combat/src/armory.rs", "symbols": ["SoundBanks::load"]},
        {"path": "crates/tor_vfs/src/lib.rs", "symbols": ["Install::sweep_order"]}
      ],
      "root_cause": "load_from_install was added to reuse the open game archives, but nothing calls it. Both callers still open the archives again. The new function also reads banks in index order, so duplicate sound ids could resolve differently from the old function.",
      "change": [
        "Make load_from_install read in Install::sweep_order, and give duplicate ids the same winner as SoundBanks::load.",
        "Pass the shared Install to both callers.",
        "Keep SoundBanks::load for the command line tools."
      ],
      "acceptance": ["A test on the real install finds that both functions produce the same ids and the same sources.", "Startup opens the sound archives once."],
      "tests": ["cargo test -p swtor_world sfx"]
    },
    {
      "id": "OH-11",
      "title": "Repeated per-frame work",
      "status": "pending", "severity": "low", "evidence": "confirmed",
      "categories": ["cpu"],
      "depends_on": ["OH-03", "OH-04"], "gates": ["G1", "G2", "G3"],
      "files": [
        {"path": "crates/viewer_lighting/src/lib.rs", "symbols": ["cached_outdoor_rooms"]},
        {"path": "crates/viewer_bodies/src/lib.rs", "symbols": ["ik_changed", "needs_world"]},
        {"path": "crates/viewer_bodies/src/driven.rs", "symbols": ["drive_and_apply"]},
        {"path": "crates/physics/src/ragdoll/world.rs", "symbols": ["places"]},
        {"path": "crates/viewer_music/src/lib.rs", "symbols": ["trigger_encounter_combat"]}
      ],
      "root_cause": "The outdoor room list is rebuilt every frame in areas that have no outdoor room, because an empty list is treated as missing. Joint matrices may be recomputed when nothing reads them. Each ragdoll allocates a new list every frame. If no combat music can be found, the search repeats every frame of the fight.",
      "change": [
        "Track whether the outdoor room list was built with a flag instead of testing for an empty list.",
        "Check every reader of scratch.world, then recompute it only when one of them needs it.",
        "Add a places_into method that fills a reused buffer.",
        "Remember a failed combat music search until the fight ends or the music bank changes."
      ],
      "acceptance": ["Tests cover the empty outdoor list and the failed music search.", "Cloth, weapons and ragdolls behave as before."],
      "tests": ["cargo test -p viewer_lighting", "cargo test -p viewer_music", "cargo test -p viewer_bodies", "cargo test -p physics"]
    },
    {
      "id": "OH-12",
      "title": "Combat pose coverage",
      "status": "pending", "severity": "medium", "evidence": "plausible",
      "categories": ["bug", "animation"],
      "depends_on": ["OH-04", "OH-05"], "gates": ["G1", "G2", "G3", "G4"],
      "files": [
        {"path": "crates/viewer_bodies/src/driven.rs", "symbols": ["has_active_layers"]},
        {"path": "crates/viewer_bodies/src/lib.rs", "symbols": ["use_body_scratch", "animate_skinned_bodies"]},
        {"path": "crates/swtor_physics/src/driver.rs", "symbols": ["Request::Die", "compute_combat_ik", "compute_combat_facial"]}
      ],
      "root_cause": "Aim, facial expression and ragdoll code runs only when another animation layer or head turn is active. Most deaths hold a death clip, so they are unaffected. A body with no death clip gets no ragdoll. A fighter with no head turn and no active clip gets no facial expression.",
      "change": [
        "Write a failing test for a body with no death clip, and another for an idle fighter with a facial expression.",
        "If they fail, include ragdoll, aim and facial state in the condition.",
        "Measure the fight scene again, because more bodies will skip the shared pose cache."
      ],
      "acceptance": ["Both tests pass.", "The fight scene's median frame time is within 3% of the OH-01 baseline."],
      "tests": ["cargo test -p viewer_bodies"],
      "drop_if": "Both tests already pass."
    },
    {
      "id": "OH-13",
      "title": "Stance animation cache key",
      "status": "pending", "severity": "low", "evidence": "plausible",
      "categories": ["bug", "animation"],
      "depends_on": [], "gates": ["G1", "G3"],
      "files": [{"path": "crates/viewer_bodies/src/driven.rs", "symbols": ["movement_set", "build_set", "stance_sets", "ClipBank"]}],
      "root_cause": "Stance animation sets are shared by folder name and stance. Each set also carries the first body's skeleton. Two bodies with the same folder and different skeletons would share the wrong one.",
      "change": ["List every folder in the game data that is used with more than one skeleton.", "If any exist, add the skeleton's identity to the stance set key and to the clip key."],
      "acceptance": ["A test gives two skeletons the same folder name, and each body keeps its own skeleton."],
      "tests": ["cargo test -p viewer_bodies"],
      "drop_if": "No folder is used with more than one skeleton."
    },
    {
      "id": "OH-14",
      "title": "Aura flag for phased units",
      "status": "pending", "severity": "low", "evidence": "plausible",
      "categories": ["bug", "simulation"],
      "depends_on": [], "gates": ["G1", "G3"],
      "files": [{"path": "crates/sim/src", "symbols": ["apply_aura", "has_active_auras", "phased_units", "unit_mut"]}],
      "root_cause": "apply_aura sets a flag through a lookup that may not find a phased unit. The unit could return with active auras and a false flag, so its auras would be skipped.",
      "change": ["Write a test that applies an aura to a phased unit and then brings the unit back.", "If it fails, recompute the flag when the unit returns."],
      "acceptance": ["The aura ticks and expires normally after the unit returns."],
      "tests": ["cargo test -p sim"],
      "drop_if": "The test already passes."
    },
    {
      "id": "OH-15",
      "title": "Driver marker and settings checks",
      "status": "pending", "severity": "low", "evidence": "plausible",
      "categories": ["bug", "cpu"],
      "depends_on": [], "gates": ["G1", "G2", "G3"],
      "files": [
        {"path": "crates/viewer_bodies/src/lib.rs", "symbols": ["NoDriver", "attach_drivers", "attach_outfit_inner"]},
        {"path": "crates/openhero/src/graphics.rs", "symbols": ["sync_graphics", "sync_upscaler"]}
      ],
      "root_cause": "A body marked as having no combat animations keeps that mark if its model is replaced on the same entity. Separately, two graphics settings systems run whenever the Game resource changes, which is probably almost every frame.",
      "change": [
        "Check whether any attach_outfit caller replaces a body on an existing entity. If one does, remove NoDriver there.",
        "Count how often the two settings systems run. If they run almost every frame, compare the settings themselves and return early when they match."
      ],
      "acceptance": ["A replaced body gets a driver.", "The settings systems do their work only when a setting changes."],
      "tests": ["cargo test -p viewer_bodies"],
      "drop_if": "No caller reuses the entity, and the settings systems do no costly work."
    },
    {
      "id": "OH-16",
      "title": "Local check script repair",
      "status": "pending", "severity": "medium", "evidence": "confirmed",
      "categories": ["tooling"],
      "depends_on": ["OH-02"], "gates": ["G1", "G3", "G5"],
      "files": [
        {"path": "scripts/ci-local.sh", "symbols": ["cargo fmt", "cargo clippy", "cargo test"]},
        {"path": "rustfmt.toml", "symbols": []}
      ],
      "root_cause": "The script stops at its first failure, and its first step is a format check. That check reported 1,658 differences in the working tree, so the lint and test steps never run. The script also excludes only the viewer crate, although the viewer has since been split into several crates.",
      "change": [
        "Update the excluded crates to include openhero, viewer_lighting, viewer_music, viewer_bodies, viewer_talk and viewer_hud. Check whether console and other crates need the same window and audio libraries.",
        "Make the script run every step and report all failures at the end.",
        "Format the code in a separate commit that contains no other change. Do this last, after the wardrobe work and the open feature branches are merged, because it will conflict with them."
      ],
      "acceptance": ["cargo fmt --all --check reports no difference.", "The script reaches the test step."],
      "note": "Clippy was not run during the review, so its warnings are unknown."
    }
  ],
  "unfinished_features": [
    {"title": "Foot placement on slopes", "detail": "The foot and slope inputs are always zero, so this code never moves a foot. Do not count it as covered."},
    {"title": "Hit direction for ragdolls", "detail": "Only a test calls set_fatal_impulse, so every death uses one of two fixed pushes."},
    {"title": "Movement blend trees", "detail": "No game code calls apply_blend_tree or evaluate_network_blend."}
  ],
  "checked_and_rejected": [
    "The shadow setting check in sync_swtor_ramp is safe.",
    "Sharing poses between bodies with nearly equal animation phases is safe.",
    "Preloaded face animation lines are cleared when a conversation ends.",
    "Terrain texture packing and the reused archive decompressor showed no fault.",
    "The spatial light grid handles full cells and positions outside the grid. Its shader side showed no fault."
  ],
  "coverage_gaps": [
    "Nothing was built, tested, linted or measured.",
    "These areas were not fully reviewed: gpu_blit and quad in flash_hud, bloom, force ghost, water, cloth, hud_bridge.rs, armory.rs, flash/sync.rs, and sim/combat_log.rs.",
    "These crates were not reviewed: cli, looktool, store, input and play.",
    "These partial items in docs/OPTIMIZATION-AUDIT.md were not rechecked: OPT-13, 14, 15, 21, 22, 23, 24, 25, 27, 31, 37, 46 and 47.",
    "The uncommitted wardrobe work was not reviewed."
  ],
  "excluded_scope": [
    "The paused four-part polish plan. Do not start its steps until the user asks.",
    "The wardrobe plan, which another session is implementing.",
    "The unfinished features listed above, which are new feature work."
  ]
}
```

## Verification

1. Complete OH-01 before any optimization, so there are results to compare against.
2. For each item, run its listed tests through `commands.test_template`. Then build with `scripts/viewer-quick.sh`.
3. Before each handoff, review the full diff and trace the changed code from its trigger to its final output.
4. Give the user the build and the item's `user_checks`. The user confirms the visual results.
5. After phase P2, repeat the OH-01 measurements and report the numbers, including any result that did not improve.
