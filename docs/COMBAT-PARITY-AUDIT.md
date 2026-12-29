# OpenHero Combat Parity Audit

> This is a record of the audit as revised on 16 December 2026, not the current state. Source paths were updated after the crates were split. Line numbers and file counts are from the audit date. Most findings have been resolved in code since: [the parity plan](combat-parity-plan/README.md) has the status of each. Current docs: [Status](STATUS.md) and [How combat and movement work](GAMEPLAY.md).

This document serves as the master index, complete file coverage matrix, stale-documentation reconciliation, and prioritized implementation roadmap for combat gameplay parity between OpenHero and Star Wars The Old Republic. It synthesizes six clean-room subsystem audits conducted against the `main` branch of OpenHero across simulation, input, world loading, Flash Scaleform HUD, fallback UI, body animation, ragdoll physics, and audio crates.

## Audit Scope and Baseline

The combat parity audit spans six gameplay subsystems across sixteen workspace crates and excludes all visual effect rendering pipelines.

### Audited Combat Subsystems

1. **Ability Execution (`OpenHero/docs/COMBAT-AUDIT-ABILITY-EXECUTION.md`, Milestone M2).** This audit covers activation legality, cast times, channeled ticks, Global Cooldown scaling, ability queueing, cooldowns, charges, interrupt lockouts, targeting modes, range checks, line of sight, auto-facing, stealth entry and breaks, cover rules, area-of-effect shapes and target caps, cast pushback, projectile hit timing, Action-mode combat overrides, and space combat controller gaps.
2. **Stats and Math (`OpenHero/docs/COMBAT-AUDIT-STATS-AND-MATH.md`, Milestone M3).** This audit covers base stats, primary and secondary and tertiary attributes, diminishing returns curves, two-roll versus single-roll hit resolution, attack-type versus damage-type mitigation, offhand dual-wield rules, damage and healing formulas, armor mitigation, criticals, surge, accuracy, defense, shield, absorb, alacrity, weapon and item stats, consumables and relics, level scaling, and non-player rank multipliers.
3. **Auras and Crowd Control (`OpenHero/docs/COMBAT-AUDIT-AURAS-AND-CC.md`, Milestone M4).** This audit covers effect chains, conditions, damage-over-time and healing-over-time effects, stacking, per-caster isolation, duration refreshing, absorb shields, Guard damage transfer, out-of-combat recovery and medpacs, cleanses, crowd control categories, break-on-damage rules, crowd-control breakers, Resolve immunity, boss immunities, and Action-mode stagger and block reactions.
4. **Classes and Resources (`OpenHero/docs/COMBAT-AUDIT-CLASSES-AND-RESOURCES.md`, Milestone M5).** This audit covers the 8 base origin classes, 16 advanced combat styles, 48 disciplines, Force, Focus, Rage, Energy, Ammo Cells, Heat, secondary resource stacks, stances and forms, ability tree utility passives, combat style switching, loadouts, and mission reward role matching.
5. **Enemy AI and Threat (`OpenHero/docs/COMBAT-AUDIT-AI-AND-THREAT.md`, Milestone M6).** This audit covers enemy aggro detection, social pack pulls, threat multipliers, taunts, Guard threat reduction, aggro switch thresholds, threat drops, enemy ability selection rules, leashing and evade resets, spawners and patrols, defeat and respawn, loot and experience, quest kill hooks, and companion combat roles and Influence scaling.
6. **UI Animation and Audio (`OpenHero/docs/COMBAT-AUDIT-UI-ANIMATION-AUDIO.md`, Milestone M7).** This audit covers Scaleform Flash HUD bindings, Bevy fallback HUD panels, action bar quickslot states, refusal text, castbars, unit frames, buff and debuff trays, nameplates, floating combat text, the death window, the combat log, the character sheet, outfitter weapon states, the ground target ring, hover silhouette highlights, hardware combat cursors, the space combat overlay, the combat animation state machine, clipsets, saberlocks, retargeting, action map events, defeat ragdolls, Wwise and voice-over audio, effect sound queues, and encounter music.

### Zero Visual Effects Scope

All visual effect rendering systems lie outside the scope of this audit. Particle emitter rules, effect particle graphs, billboard rendering, shader uniforms, `animated_vfx`, `animated_uv`, `animated_flipbook`, screen-space distortion (`distortion.rs`), accumulation trails (`accum_trails.rs`), temporary effect point lights and projectors (`projectors_lights.rs`), lightning arc ribbons (`fx/lightning.rs`), blaster bolt mesh shaders, and lightsaber blade glow shaders were excluded from every subsystem audit. Excluded pure-VFX files include `crates/swtor_combat_data/src/fx.rs`, `crates/swtor_combat_data/src/fx_hue.rs`, `crates/swtor_combat_data/tests/fx_resolve_parity.rs`, `crates/openhero/tests/fx_shader_fresnel_parity.rs`, `crates/viewer_bodies/src/{accum_trails,distortion,fx_batches,fx_budget,fx_eval}.rs`, `crates/viewer_bodies/src/fx/{attach,lightning,materials,particle_sim,particle_trail,particles,projectors_lights,spawn_nodes,step}.rs`, and `crates/fmt_swtor/src/{fxlightning,fxnode,fxparam,fxparticle,fxspec}.rs` plus `crates/fmt_swtor/tests/fx_parser_parity.rs`. Only non-visual projectile timing (`ProjectileOracle` in `projectile_oracle.rs`, `blaster.rs`, `fx/script.rs`, `fx/graph.rs`, `fx/place.rs`), weapon draw or stow holds (`fx/appearance.rs`), animation body notes (`push_body_notes`), and sound queue hooks (`FxSoundQueue`, `AttenuatedSoundEvent` in `fx/mod.rs`, `fx/registry.rs`, `fx/graph.rs`, `fx/appearance.rs`) were audited.

### Unmounted Retail Install Baseline

The retail game drive at `/run/media/system/SSD2/` and `/run/media/system/SSD2/Games/Steamlibrary/steamapps/common/Star Wars - The Old Republic` was unmounted and unavailable throughout this audit. Live `.tor` archive queries, live `swtor.exe` execution, and live retail packet captures could not run against the Steam installation during Milestones M2 through M8. Every Star Wars The Old Republic rule therefore cites local binary-analysis reference consolidations in `/run/media/system/HD2/working files/swtor-binary-notes/`, already-captured schema census files under `OpenHero/docs/census/`, `OpenHero/docs/REFERENCES.md`, `OpenHero/docs/EMULATOR-CROSS-REFERENCE.md`, captured retail emulator tables, or published online combat documentation. Server-side calculations and archive fields that remain unconfirmed without live install access or retail server logs carry the explicit `[UNVERIFIED]` tag.

On `2026-12-16`, a revision pass back-ported verified Phase 1 GOM combat constants and clean-room client binary findings into the six subsystem audit documents. Remaining open uncertainties were triaged by resolution source into `[UNVERIFIED - Archive]`, `[UNVERIFIED - Server]`, and `[UNVERIFIED - Archive + Server]`.

## Master Crate and File Coverage Matrix

The audit specification partitions sixteen combat-relevant workspace crates into `197` In-Scope Rust source files, comprising `191` non-example files across `src/` and `6` combat census example files in `crates/cli/examples/`. Six additional workspace crates (`looktool` with `14` files, `movie` with `2` files, `store` with `1` file, `tor_vfs` with `9` files, `viewer_lighting` with `2` files, and `viewer_talk` with `1` file) contain purely non-combat tooling, media, virtual filesystem, lighting, or dialogue systems and are excluded as whole crates.

| Crate | Non-Example `.rs` Files | In-Scope Non-Example Files | In-Scope Example Files | Total In-Scope Files | Excluded VFX Files | Excluded Non-Combat Files |
| --- | --- | --- | --- | --- | --- | --- |
| `sim` | 14 | 14 | 0 | 14 | 0 | 0 |
| `play` | 9 | 9 | 0 | 9 | 0 | 0 |
| `swtor_prep` | 6 | 5 | 0 | 5 | 0 | 1 |
| `swtor_world` | 65 | 28 | 0 | 28 | 3 | 34 |
| `openhero` | 70 | 41 | 0 | 41 | 1 | 28 |
| `flash_hud` | 32 | 27 | 0 | 27 | 0 | 5 |
| `viewer_hud` | 8 | 7 | 0 | 7 | 0 | 1 |
| `viewer_bodies` | 25 | 11 | 0 | 11 | 14 | 0 |
| `viewer_music` | 2 | 2 | 0 | 2 | 0 | 0 |
| `fmt_swtor` | 51 | 25 | 0 | 25 | 6 | 20 |
| `input` | 2 | 2 | 0 | 2 | 0 | 0 |
| `tuning` | 2 | 2 | 0 | 2 | 0 | 0 |
| `physics` | 9 | 8 | 0 | 8 | 0 | 1 |
| `viewer` | 48 | 3 | 0 | 3 | 0 | 45 |
| `console` | 5 | 2 | 0 | 2 | 0 | 3 |
| `cli` | 20 | 5 | 6 | 11 | 0 | 15 |
| **Total** | **368** | **191** | **6** | **197** | **24** | **153** |

The `48` non-example count for `crates/viewer` comprises `47` source files under `crates/viewer/src/` plus `crates/viewer/build.rs`. The `15` excluded non-combat non-example files in `crates/cli` sit alongside `112` excluded non-combat example files in `crates/cli/examples/`.

### Complete In-Scope File Coverage Table

Every one of the `197` In-Scope Rust files is verified to exist on disk under `OpenHero/crates/` and is mapped below to its Primary (`P`) and Secondary (`S`) subsystem audit deliverables (`M2` through `M7`) and Master integration verification (`M8`).

| File Path | Primary Audit | Secondary Audits | Verified In Audits |
| --- | --- | --- | --- |
| `crates/sim/src/lib.rs` | M2 | M3, M4, M5, M6 | M2, M3, M4, M5, M6 |
| `crates/sim/src/ai.rs` | M6 | None | M6 |
| `crates/sim/src/aura.rs` | M4 | M3, M5, M6 | M3, M4, M5, M6 |
| `crates/sim/src/aura_tests.rs` | M4 | None | M4 |
| `crates/sim/src/autopilot.rs` | M2 | None | M2 |
| `crates/sim/src/combat_log.rs` | M7 | None | M7 |
| `crates/sim/src/defeat.rs` | M6 | M4, M7 | M4, M6, M7 |
| `crates/sim/src/demo.rs` | M6 | M2, M3 | M2, M3, M6 |
| `crates/sim/src/pop.rs` | M6 | None | M6 |
| `crates/sim/src/quests.rs` | M6 | None | M6 |
| `crates/sim/src/reaction.rs` | M4 | None | M4 |
| `crates/sim/src/resolve.rs` | M3 | M4 | M3, M4 |
| `crates/sim/src/tests.rs` | M2 | M3 | M2, M3 |
| `crates/sim/src/tuning.rs` | M2 | M3, M4, M5, M6 | M2, M3, M4, M5, M6 |
| `crates/play/src/lib.rs` | M2 | None | M2 |
| `crates/play/src/camera.rs` | M2 | None | M2 |
| `crates/play/src/interact.rs` | M2 | M7 | M2, M7 |
| `crates/play/src/motion.rs` | M2 | None | M2 |
| `crates/play/src/queue.rs` | M2 | None | M2 |
| `crates/play/src/repeat.rs` | M2 | None | M2 |
| `crates/play/src/rotation.rs` | M2 | M5 | M2, M5 |
| `crates/play/src/steer.rs` | M2 | None | M2 |
| `crates/play/src/targeting.rs` | M2 | M7 | M2, M7 |
| `crates/swtor_prep/src/lib.rs` | M2 | M3, M4, M6 | M2, M3, M4, M6 |
| `crates/swtor_prep/src/combat.rs` | M2 | M3, M4, M5, M6 | M2, M3, M4, M5, M6 |
| `crates/swtor_prep/src/stats.rs` | M3 | M5 | M3, M5 |
| `crates/swtor_prep/src/camera.rs` | M2 | None | M2 |
| `crates/swtor_prep/src/conventions.rs` | M2 | M4 | M2 |
| `crates/swtor_world/src/lib.rs` | M2 | M3, M4 | M2, M3, M4 |
| `crates/swtor_combat_data/src/abilities.rs` | M2 | M3, M4, M5 | M2, M3, M4, M5 |
| `crates/swtor_combat_data/src/actions.rs` | M7 | None | M7 |
| `crates/swtor_world/src/appearance.rs` | M7 | None | M7 |
| `crates/swtor_combat_data/src/appearance_script.rs` | M7 | M2 | M2, M7 |
| `crates/swtor_combat_data/src/arsenal.rs` | M5 | M2, M3, M4, M6 | M2, M3, M4, M5, M6 |
| `crates/swtor_combat_data/src/auras.rs` | M4 | M2, M3, M5, M6 | M2, M4, M5, M6 |
| `crates/swtor_combat_data/src/classes.rs` | M5 | M2, M3 | M2, M3, M5 |
| `crates/swtor_world/src/clips.rs` | M7 | None | M7 |
| `crates/swtor_world/src/clipset.rs` | M7 | None | M7 |
| `crates/swtor_world/src/collision.rs` | M2 | M6 | M2, M6 |
| `crates/swtor_combat_data/src/combat.rs` | M3 | M2, M4, M5, M6 | M2, M3, M4, M5, M6 |
| `crates/swtor_combat_data/src/combat_audio.rs` | M7 | None | M7 |
| `crates/swtor_story/src/companions.rs` | M6 | None | M6 |
| `crates/swtor_combat_data/src/conditions.rs` | M4 | M2, M5 | M2, M4, M5 |
| `crates/swtor_physics/src/driver.rs` | M7 | None | M7 |
| `crates/swtor_combat_data/src/effect_program.rs` | M2 | M3, M4 | M2, M3, M4 |
| `crates/swtor_combat_data/src/encounter.rs` | M6 | None | M6 |
| `crates/swtor_story/src/hydra.rs` | M6 | M2 | M2, M6 |
| `crates/swtor_combat_data/src/loadout.rs` | M5 | M2, M3, M4, M6 | M2, M3, M5, M6 |
| `crates/swtor_world/src/music.rs` | M7 | None | M7 |
| `crates/swtor_world/src/names.rs` | M6 | None | M6 |
| `crates/swtor_story/src/patrols.rs` | M6 | None | M6 |
| `crates/swtor_story/src/pop.rs` | M6 | None | M6 |
| `crates/swtor_world/src/retarget.rs` | M7 | None | M7 |
| `crates/swtor_world/src/sfx.rs` | M7 | None | M7 |
| `crates/swtor_world/src/spawners.rs` | M6 | None | M6 |
| `crates/swtor_world/src/ui.rs` | M7 | None | M7 |
| `crates/openhero/src/main.rs` | M2 | M3, M4, M6, M7 | M2, M3, M4, M6, M7 |
| `crates/viewer_combat/src/combat_input.rs` | M2 | M3, M4, M6, M7 | M2, M3, M4, M6, M7 |
| `crates/openhero/src/hud_bridge.rs` | M7 | M4, M5 | M4, M5, M7 |
| `crates/viewer_combat/src/armory.rs` | M2 | M3, M4, M5, M6, M7 | M2, M3, M4, M5, M6, M7 |
| `crates/openhero/src/config.rs` | M2 | M7 | M2, M3, M4, M7 |
| `crates/openhero/src/harness.rs` | M2 | M4 | M2, M3, M4 |
| `crates/openhero/src/control.rs` | M2 | M4 | M2, M3, M4 |
| `crates/viewer_area/src/pop.rs` | M6 | None | M6 |
| `crates/openhero/src/spawner.rs` | M6 | None | M6 |
| `crates/openhero/src/experience.rs` | M6 | M3 | M3, M6 |
| `crates/viewer_combat/src/loot.rs` | M6 | None | M6 |
| `crates/viewer_combat/src/loot_tables.rs` | M6 | None | M6 |
| `crates/openhero/src/object_scripts.rs` | M2 | M6 | M2, M3, M4, M6 |
| `crates/viewer_area/src/hydra_runner.rs` | M2 | M6 | M2, M3, M4, M6 |
| `crates/openhero/src/charselect.rs` | M5 | None | M5 |
| `crates/openhero/src/ccs.rs` | M5 | None | M5 |
| `crates/openhero/src/story.rs` | M6 | None | M6 |
| `crates/openhero/src/hover_glow.rs` | M7 | None | M7 |
| `crates/viewer_combat/src/target_ring.rs` | M7 | M2 | M2, M7 |
| `crates/openhero/src/cursor_art.rs` | M7 | None | M7 |
| `crates/openhero/src/flash/alignment.rs` | M7 | None | M7 |
| `crates/openhero/src/flash/bevy_char_sheet.rs` | M3 | M7 | M3, M7 |
| `crates/openhero/src/flash/char_stats.rs` | M3 | M7 | M3, M7 |
| `crates/openhero/src/flash/commands.rs` | M7 | M4, M5 | M4, M5, M7 |
| `crates/openhero/src/flash/death_window.rs` | M7 | None | M7 |
| `crates/openhero/src/flash/destroy.rs` | M7 | None | M7 |
| `crates/openhero/src/flash/discipline.rs` | M5 | M7 | M5, M7 |
| `crates/openhero/src/flash/docks.rs` | M7 | None | M7 |
| `crates/openhero/src/flash/flytext_ui.rs` | M7 | None | M7 |
| `crates/openhero/src/flash/input.rs` | M7 | None | M7 |
| `crates/openhero/src/flash/inventory_ui.rs` | M3 | M4, M7 | M3, M4, M7 |
| `crates/openhero/src/flash/live_trace_tests.rs` | M7 | None | M7 |
| `crates/openhero/src/flash/loot_ui.rs` | M7 | M6 | M6, M7 |
| `crates/openhero/src/flash/mission_reward.rs` | M5 | M7 | M5, M7 |
| `crates/openhero/src/flash/mod.rs` | M7 | None | M7 |
| `crates/openhero/src/flash/outfitter.rs` | M7 | None | M7 |
| `crates/openhero/src/flash/panel_data.rs` | M7 | M5 | M5, M7 |
| `crates/openhero/src/flash/panels_sync.rs` | M7 | M3, M5 | M3, M5, M7 |
| `crates/openhero/src/flash/portraits.rs` | M7 | None | M7 |
| `crates/openhero/src/flash/sync.rs` | M7 | M3, M4, M5 | M3, M4, M5, M7 |
| `crates/openhero/src/flash/worn_look.rs` | M7 | None | M7 |
| `crates/flash_hud/src/lib.rs` | M7 | None | M7 |
| `crates/flash_hud/src/backends.rs` | M7 | None | M7 |
| `crates/flash_hud/src/bridge.rs` | M7 | M5, M6 | M5, M6, M7 |
| `crates/flash_hud/src/convert.rs` | M7 | None | M7 |
| `crates/flash_hud/src/flytext.rs` | M7 | None | M7 |
| `crates/flash_hud/src/gpu_blit.rs` | M7 | None | M7 |
| `crates/flash_hud/src/hsl_enums.rs` | M7 | M5 | M5, M7 |
| `crates/flash_hud/src/invoke_table.rs` | M7 | M4, M6 | M4, M6, M7 |
| `crates/flash_hud/src/live_image.rs` | M7 | None | M7 |
| `crates/flash_hud/src/nameplates.rs` | M7 | None | M7 |
| `crates/flash_hud/src/options.rs` | M7 | None | M7 |
| `crates/flash_hud/src/panels.rs` | M7 | None | M7 |
| `crates/flash_hud/src/quad.rs` | M7 | None | M7 |
| `crates/flash_hud/src/space_overlay.rs` | M7 | M2 | M2, M7 |
| `crates/flash_hud/src/tests.rs` | M7 | None | M7 |
| `crates/flash_hud/src/thread.rs` | M7 | None | M7 |
| `crates/flash_hud/src/ttf.rs` | M7 | None | M7 |
| `crates/flash_hud/src/ext/mod.rs` | M7 | None | M7 |
| `crates/flash_hud/src/ext/gets_ability.rs` | M7 | M2 | M2, M7 |
| `crates/flash_hud/src/ext/gets_character.rs` | M7 | M3, M5, M6 | M3, M5, M6, M7 |
| `crates/flash_hud/src/ext/gets_general.rs` | M7 | M5, M6 | M5, M6, M7 |
| `crates/flash_hud/src/ext/gets_item.rs` | M7 | M3, M4, M6 | M3, M4, M6, M7 |
| `crates/flash_hud/src/ext/gets_world.rs` | M7 | None | M7 |
| `crates/flash_hud/src/game/mod.rs` | M7 | None | M7 |
| `crates/flash_hud/src/game/images.rs` | M7 | None | M7 |
| `crates/flash_hud/src/game/profiles.rs` | M7 | None | M7 |
| `crates/flash_hud/src/game/strings.rs` | M7 | None | M7 |
| `crates/viewer_hud/src/lib.rs` | M7 | None | M7 |
| `crates/viewer_hud/src/apply.rs` | M7 | None | M7 |
| `crates/viewer_hud/src/model.rs` | M7 | None | M7 |
| `crates/viewer_hud/src/spawn.rs` | M7 | None | M7 |
| `crates/viewer_hud/src/style.rs` | M7 | None | M7 |
| `crates/viewer_hud/src/tests.rs` | M7 | None | M7 |
| `crates/viewer_hud/src/uiart.rs` | M7 | None | M7 |
| `crates/viewer_bodies/src/lib.rs` | M7 | None | M7 |
| `crates/viewer_bodies/src/driven.rs` | M7 | None | M7 |
| `crates/viewer_bodies/src/saberlock.rs` | M7 | None | M7 |
| `crates/viewer_fx/src/projectile_oracle.rs` | M2 | None | M2 |
| `crates/viewer_fx/src/blaster.rs` | M2 | None | M2 |
| `crates/viewer_fx/src/fx/mod.rs` | M7 | None | M7 |
| `crates/viewer_fx/src/fx/registry.rs` | M7 | None | M7 |
| `crates/viewer_fx/src/fx/script.rs` | M2 | None | M2 |
| `crates/viewer_fx/src/fx/graph.rs` | M2, M7 | None | M2, M7 |
| `crates/viewer_fx/src/fx/appearance.rs` | M7 | None | M7 |
| `crates/viewer_fx/src/fx/place.rs` | M2 | None | M2 |
| `crates/viewer_music/src/lib.rs` | M7 | None | M7 |
| `crates/viewer_music/src/sfx.rs` | M7 | None | M7 |
| `crates/fmt_swtor/src/lib.rs` | M2 | None | M2 |
| `crates/fmt_swtor/src/aam.rs` | M7 | None | M7 |
| `crates/fmt_swtor/src/acb.rs` | M7 | None | M7 |
| `crates/fmt_swtor/src/amx.rs` | M7 | None | M7 |
| `crates/fmt_swtor/src/appearance.rs` | M7 | None | M7 |
| `crates/fmt_swtor/src/appearance_xml.rs` | M7 | None | M7 |
| `crates/fmt_swtor/src/charspec.rs` | M7 | None | M7 |
| `crates/fmt_swtor/src/gfx.rs` | M7 | None | M7 |
| `crates/fmt_swtor/src/gom/mod.rs` | M2 | None | M2 |
| `crates/fmt_swtor/src/gom/bucket.rs` | M2 | None | M2 |
| `crates/fmt_swtor/src/gom/effect.rs` | M2 | M4 | M2, M4 |
| `crates/fmt_swtor/src/gom/epp.rs` | M2 | None | M2 |
| `crates/fmt_swtor/src/gom/fields.rs` | M2 | None | M2 |
| `crates/fmt_swtor/src/gom/known.rs` | M2 | M3, M4, M5, M6 | M2, M3, M4, M5, M6 |
| `crates/fmt_swtor/src/gom/pack.rs` | M2 | None | M2 |
| `crates/fmt_swtor/src/gom/prototype.rs` | M2 | None | M2 |
| `crates/fmt_swtor/src/gom/schema.rs` | M2 | None | M2 |
| `crates/fmt_swtor/src/gom/tests.rs` | M2 | None | M2 |
| `crates/fmt_swtor/src/jba.rs` | M7 | None | M7 |
| `crates/fmt_swtor/src/mph.rs` | M7 | None | M7 |
| `crates/fmt_swtor/src/scpt.rs` | M2 | None | M2 |
| `crates/fmt_swtor/src/stb.rs` | M7 | None | M7 |
| `crates/fmt_swtor/src/swf.rs` | M7 | None | M7 |
| `crates/fmt_swtor/src/ui_xml.rs` | M7 | None | M7 |
| `crates/fmt_swtor/src/wwise.rs` | M7 | None | M7 |
| `crates/input/src/lib.rs` | M2 | M7 | M2, M7 |
| `crates/input/src/options.rs` | M2 | M5, M7 | M2, M5, M7 |
| `crates/tuning/src/lib.rs` | M2 | None | M2 |
| `crates/tuning/src/sets.rs` | M2 | M7 | M2, M7 |
| `crates/physics/src/lib.rs` | M7 | None | M7 |
| `crates/physics/src/ragdoll/mod.rs` | M7 | None | M7 |
| `crates/physics/src/ragdoll/auto.rs` | M7 | None | M7 |
| `crates/physics/src/ragdoll/body.rs` | M7 | None | M7 |
| `crates/physics/src/ragdoll/cut.rs` | M7 | None | M7 |
| `crates/physics/src/ragdoll/humanoid.rs` | M7 | None | M7 |
| `crates/physics/src/ragdoll/probes.rs` | M7 | None | M7 |
| `crates/physics/src/ragdoll/world.rs` | M7 | None | M7 |
| `crates/viewer/src/state.rs` | M2 | M7 | M2, M7 |
| `crates/viewer/src/options.rs` | M2 | M7 | M2, M7 |
| `crates/viewer/src/tune.rs` | M2 | M7 | M2, M7 |
| `crates/console/src/lib.rs` | M2 | None | M2 |
| `crates/console/src/script.rs` | M2 | None | M2 |
| `crates/cli/src/main.rs` | None | M3 | M3 |
| `crates/cli/src/arena.rs` | None | M6 | M6 |
| `crates/cli/src/spawners.rs` | None | M6 | M6 |
| `crates/cli/src/probe.rs` | None | M2, M6, M7 | M2, M8 |
| `crates/cli/src/content.rs` | None | M6, M7 | M6, M8 |
| `crates/cli/examples/combat_census.rs` | None | M3 | M3 |
| `crates/cli/examples/effect_conditions_census.rs` | None | M2, M4 | M2, M4 |
| `crates/cli/examples/effect_layout.rs` | None | M2, M4 | M2, M4 |
| `crates/cli/examples/effect_tree.rs` | None | M2, M4 | M2, M4 |
| `crates/cli/examples/epp_trigger_census.rs` | None | M2 | M2 |
| `crates/cli/examples/cond_ops.rs` | None | M2, M4 | M2, M4 |

### Explicit Visual Effects and Non-Combat Exclusions

1. **Crate `swtor_world` (`3` VFX-Excluded and `34` Non-Combat Excluded).** The VFX-excluded files are `crates/swtor_combat_data/src/fx.rs`, `crates/swtor_combat_data/src/fx_hue.rs`, and `crates/swtor_combat_data/tests/fx_resolve_parity.rs`. The non-combat excluded files are `arealist.rs`, `areas.rs`, `atlas.rs`, `camera_table.rs`, `catalog.rs`, `cloth.rs`, `creator.rs`, `cutscene.rs`, `detail.rs`, `elevators.rs`, `face.rs`, `lighting.rs`, `lights.rs`, `loading.rs`, `looks.rs`, `map_notes.rs`, `materials.rs`, `minimap.rs`, `models.rs`, `occlusion.rs`, `overlays.rs`, `palette.rs`, `pcs.rs`, `placeables.rs`, `preset.rs`, `quest_rewards.rs`, `quests.rs`, `sampler.rs`, `skin.rs`, `story.rs`, `talk.rs`, `taxi.rs`, `terrain.rs`, and `water.rs`. Although `crates/swtor_story/src/quest_rewards.rs` was cross-checked by M5 for mission reward eligibility (`RewardItem::is_for`), it remains excluded as a non-combat mission utility file.
2. **Crate `openhero` (`1` VFX-Excluded and `28` Non-Combat Excluded).** The VFX-excluded file is `crates/openhero/tests/fx_shader_fresnel_parity.rs`. The non-combat excluded files are `alloc_probe.rs`, `area_exits.rs`, `area_stream.rs`, `area_switch.rs`, `area_triggers.rs`, `cast.rs`, `character_shader_tests.rs`, `creator.rs`, `elevators.rs`, `grass.rs`, `loading_screen.rs`, `map_givers.rs`, `mission_markers.rs`, `perf.rs`, `portrait.rs`, `scene_setup.rs`, `sit.rs`, `stall_probe.rs`, `taxi.rs`, `uploads.rs`, `window_brand.rs`, and `src/flash/{collections,holocom,map_markers,maps,menubar_ui,render,vendor}.rs`. Although `crates/viewer_area/src/area_stream.rs` was cross-checked by M6 for spawner queuing and ambient patrols, it remains categorized under area streaming rather than combat AI.
3. **Crates `swtor_prep`, `flash_hud`, `viewer_hud`, `physics`, and `console` (`11` Non-Combat Excluded).** Excluded non-combat files are `crates/swtor_prep/src/wheel.rs` (dialogue wheel), `crates/flash_hud/src/{collections,dialog,front_end,menubar}.rs` and `crates/flash_hud/src/ext/gets_collections.rs` (collections, dialogue, front-end, and menubar UI, though `gets_collections.rs` was additionally checked by M7), `crates/viewer_hud/src/talk.rs` (dialogue fallback), `crates/physics/src/cloth.rs` (cloth physics), and `crates/console/src/{gpu_times,video,vitals}.rs` (profiler and video commands).
4. **Crate `viewer_bodies` (`14` VFX-Excluded).** The excluded VFX files are `crates/viewer_bodies/src/{accum_trails,distortion,fx_batches,fx_budget,fx_eval}.rs` and `crates/viewer_bodies/src/fx/{attach,lightning,materials,particle_sim,particle_trail,particles,projectors_lights,spawn_nodes,step}.rs`.
5. **Crate `fmt_swtor` (`6` VFX-Excluded and `20` Non-Combat Excluded).** The VFX-excluded files are `crates/fmt_swtor/src/{fxlightning,fxnode,fxparam,fxparticle,fxspec}.rs` and `crates/fmt_swtor/tests/fx_parser_parity.rs`. The non-combat excluded files are `animsettings.rs`, `area.rs`, `body_bounds.rs`, `clo.rs`, `cnv.rs`, `dds.rs`, `dds_bc7.rs`, `envmat.rs`, `facefx.rs`, `gr2/{mod,tests}.rs`, `hms.rs`, `mapnotes.rs`, `mat.rs`, `math.rs`, `palette.rs`, `qst.rs`, `stg.rs`, `tex.rs`, and `wtr.rs`.
6. **Crates `viewer` and `cli` (`45` Non-Combat/Rendering Excluded in `viewer`, `15` `src/` and `112` `examples/` Excluded in `cli`).** Excluded `viewer` files comprise `build.rs` and `44` rendering, shader, terrain, material, water, skydome, and creature rendering files (including `creature.rs`, `animated_vfx.rs`, `animated_uv.rs`, and `animated_flipbook.rs`). Excluded `cli` files are the `15` non-combat format commands in `crates/cli/src/` and the `112` non-combat inspection scripts in `crates/cli/examples/`.

### Coverage Verification Outcome

All `197` In-Scope files across all `16` crates are present on disk and appear in both the `M2` through `M7` subsystem audits and this Master Crate and File Coverage Matrix with zero omissions. In particular, `crates/cli/src/probe.rs` (`tor probe`, orchestrating headless area, spawner, clip, and walk checks) is verified in `M2` and `M8`, while `crates/cli/src/content.rs` (`tor coverage`, auditing area spawner heads, conversations, and voice banks) is verified in `M6` and `M8`.

## Cross-Subsystem Parity Summary

Across the six clean-room subsystem audits (`M2` through `M7`), OpenHero records `94` Parity behaviors, `110` Divergence findings, `83` Missing Features, `47` Open Uncertainties entries, and `159` inline `[UNVERIFIED]` citations.

| Subsystem Audit | Deliverable File | Parity Items | Divergence Items | Missing Features | Open Uncertainties | Inline `[UNVERIFIED]` Tags |
| --- | --- | --- | --- | --- | --- | --- |
| Ability Execution (M2) | `OpenHero/docs/COMBAT-AUDIT-ABILITY-EXECUTION.md` | 19 | 15 | 11 | 6 | 47 |
| Stats and Math (M3) | `OpenHero/docs/COMBAT-AUDIT-STATS-AND-MATH.md` | 14 | 17 | 15 | 12 | 40 |
| Auras and Crowd Control (M4) | `OpenHero/docs/COMBAT-AUDIT-AURAS-AND-CC.md` | 20 | 16 | 10 | 9 | 23 |
| Classes and Resources (M5) | `OpenHero/docs/COMBAT-AUDIT-CLASSES-AND-RESOURCES.md` | 11 | 20 | 8 | 4 | 12 |
| Enemy AI and Threat (M6) | `OpenHero/docs/COMBAT-AUDIT-AI-AND-THREAT.md` | 16 | 29 | 23 | 11 | 32 |
| UI Animation and Audio (M7) | `OpenHero/docs/COMBAT-AUDIT-UI-ANIMATION-AUDIO.md` | 14 | 13 | 16 | 5 | 5 |
| **Total (M2 through M7)** | **Six Clean-Room Subsystem Audits** | **94** | **110** | **83** | **47** | **159** |

Following the `2026-12-16` revision pass over the `47` Open Uncertainties in the baseline table above, `7` items are now verified (`SM-U01`, `SM-U02`, `SM-U03`, `SM-U05`, `SM-U06`, `SM-U10`, `AI-U01`), `4` items are partially settled on the client or GOM side (`AE-U03`, `CR-U03`, `UI-U01`, `UI-U04`), and `36` items remain open across `Archive` (`11`), `Server` (`19`), and `Archive + Server` (`6`).

### Key Cross-Cutting Findings

1. **Disconnected Stat, Gear, and Dynamic Ability Math Pipeline (`M3`, `M4`, `M5`, `M7`).** Offline crates (`swtor_prep::stats`, `swtor_world::combat::read_loadout`, `sim::resolve::stats_from_sheet`) implement SWTOR's exact diminishing returns curves and linear Bonus Damage (`0.20` Mastery, `0.23` Power) and Bonus Healing (`0.14` Mastery, `0.17` Power) coefficients, yet `openhero` never calls them at runtime. Instead, `armory::arm_player` bakes ability damage once using `bonus_damage: 0.0` and a synthetic weapon, `Unit::new` starts at `Stats::PLAYER` and `pace: 100`, `panels_sync.rs` syncs only `Unit.stats.armour` using the obsolete level-50 `240 * level + 800` formula, `combat::definition` leaves every ability at `DamageType::Kinetic`, `stats::sheet` leaves `surge_percent` fixed at `50.0%`, `resolve::resolve` performs two independent RNG rolls for Crit and Shield without checking `DamageType`, and `char_stats::detail_fields` reports `0.0` for all primary attributes and alacrity.
2. **Alacrity Exclusion and Scaling Gaps Across Execution, Resources, and UI (`M2`, `M3`, `M5`, `M7`).** `sim::World::use_ability` scales every cast, channel, GCD, and cooldown by `Unit.pace` without reading `ablIgnoreAlacrity` (`5,779` records) or `effIgnoreAlacrity` (`17,397` records), while `swtor_prep::combat::Pool::advance` omits `Unit.pace` scaling on Energy, Heat, Ammo, and Force regeneration, and `hud_bridge::flash_feed` passes fixed `sim::GCD` rather than alacrity-scaled GCD duration to quickslots.
3. **Resource Pool Conflation and Wrong Flash HUD Style Codes (`M5`, `M7`).** `swtor_world::arsenal::CLASS_KITS` collapses all `16` combat styles into `Resource::{Focus, Energy, Force}`, giving Shadow and Assassin `600` Force instead of `100`, running Bounty Hunter Heat backwards as `100..0` Energy, presenting Trooper 12-Cell Ammo as 100-point Energy, omitting the fourth Energy regen bracket, leaving `swtor_prep::combat::Stacks` unwired (`Centering`, `Fury`, `Upper Hand`, `Tactical Advantage`, `Supercharge`, `Energy Lodes`), and sending wrong `ENERGY_STYLE_*` codes (`2.0` for Energy and `3.0` for Focus instead of `2` Focus, `3` Rage, `4` Energy, `5` Heat, and `6..9` Ammo) in `hud_bridge::flash_feed`.
4. **Over-Aggressive `player_kit` Filtering (`M2`, `M4`, `M5`, `M6`).** `swtor_world::arsenal::player_kit` discards every active ability except `basic`, `interrupt`, `strikes`, `taunts`, `heals`, and self-only `max_range_metres <= 0.0` guards, removing player `Guard`, class cleanses, `ablUseableWhileStunned` CC-breakers, zero-damage mezzes, threat drops, and class buffs from playable bars.
5. **Effect Boolean Logic, Condition, and Flag Drops (`M2`, `M4`, `M5`, `M6`).** `swtor_world::auras` ignores `effPostfixElements` RPN `And`/`Or` stacks (even though `effect_program.rs` evaluates them), passes `14` runtime conditions unconditionally, and omits `effStackLimitIsByCaster`, `effStackLimitIsByTag`, `effStackLimitRelevantTags`, and `effStackLimitIsMultiTarget`. Simultaneously, `abilities.rs` and `combat.rs` omit `ablIsLineOfSightChecked`, `ablTargetArc`, `ablCooldownTimerSpecs`, `ablBreaksStealth`, `ablCanCastWhileMoving`, `ablUseableWhileStunned`, `ablUseableWhileSilenced`, `ablUsesSpellPushback`, `effIgnoresCover`, `ACTION_THREAT`, and `P_KNOCKDOWN`, while `player_kit` omits all `.utility` and `_mods` `apc.*` packages and evaluates `cnd.*` trees with an incomplete `PlayerContext`.
6. **Threat, Taunt, Tank Stance, and Guard Desynchronization (`M3`, `M4`, `M6`).** `Unit.tank_stance` is never set to `true` for any tank discipline, uses `250` (`2.5x`) rather than the verified `3.0x` (`+200%` threat per GOM `stat 81 = +2.0`), `record_heal_threat` omits both `tank_stance` and `Stat::Threat` (`-250` on Guarded healers), `Brain::highest_threat_target` and `Brain::taunt` apply a flat `110%` cutoff at all ranges rather than `130%` beyond `4.0 m`, `TAUNT_DAMAGE_CUT` (`30%`) skips player targets and periodic/follow-up hits, `Redirect` hardcodes `16 m` (`1,600 cm`) instead of `15 m` without a PvP flag, and `swtor_prep::combat::ThreatRules` remains dead code.
7. **Execution, Resolve, and Client-to-Simulation Coupling Gaps (`M2`, `M4`, `M7`).** The `combat_input::step` system updates client `g.facing` without syncing `sim::Unit::facing_deg`. Both `sim::World::land_flights` and `ProjectileOracle` advance on independent clocks. Player cursor input never emits `Aim::Ground`, and `Collision::segment_blocked` is never called for ability line of sight. Resolve skips non-player units, omits overflow, drains pre-full meters at `100/s` instead of `25/s`, omits the `5 s` grace plus `100/s` white-bar drain, omits mezzes and knockbacks and pulls, and never emits `onPlayerStaminaUpdate`. In addition, `armory.rs` leaves `u.staggerable = true` on spawned Champions and Bosses, `hud_bridge.rs` omits Focus Target, Party, Companion, center-screen refusal banner, and `SpaceOverlayMovie` synchronization, and both `physics::ragdoll` (`SWTOR_PLAN`) and `music::encounter_music_for_cue` have zero runtime callers.
8. **Data-Only Companion Status (`M3`, `M5`, `M6`, `M7`).** Although `swtor_world::companions` parses all `189` `chrCompanionInfo_Prototype` kits, `8` class rosters, and `187` contacts, and `sim::quests::Log::influence` stores affinity, no companion entity spawns in gameplay, scales by `Presence` and Influence `1..50`, executes Tank/DPS/Heal AI, or updates Flash companion frames.

## Stale Documentation Reconciliation

The two legacy audit documents `OpenHero/docs/HARDCODED-GAMEPLAY-AUDIT.md` (dated `2026-12-06`) and `OpenHero/docs/DATA-UNKNOWNS.md` (dated `2026-12-02` with partial `2026-12-03`, `2026-12-06`, and `2026-12-09` header notes) remain unmodified on disk. Every outdated, superseded, or internally contradictory claim in both documents is reconciled below against the verified `main` code paths documented in Milestones M2 through M7.

### Reconciliation of `HARDCODED-GAMEPLAY-AUDIT.md`

| Legacy Claim and Location | Current `main` State Verified in M2 through M7 | Reconciliation Status |
| --- | --- | --- |
| Snapshot banner (`HARDCODED-GAMEPLAY-AUDIT.md` line 5) stops at `2026-12-06` `dynamic-data` and omits newer combat systems | Subsequent `main` work added `sim::aura`, `sim::reaction`, `sim::combat_log`, `openhero/src/flash/` (`21` files), `viewer_bodies/src/saberlock.rs`, `swtor_world/src/{combat_audio,companions,encounter,patrols,pop}.rs`, and `openhero/src/{ccs,charselect,loot,experience,story,hydra_runner}.rs`. | Superseded snapshot |
| Missing legacy file citation for deleted `flash.rs` in `openhero` (lines 36, 45, 97) | The legacy `flash.rs` module no longer exists on disk and was split into `crates/openhero/src/flash/` (`21` files) plus `crates/openhero/src/hud_bridge.rs`. | Obsolete path |
| Missing legacy file citation for deleted `game.rs` in `flash_hud` (line 89) | The legacy `game.rs` module no longer exists on disk and was split into `crates/flash_hud/src/game/{mod,images,profiles,strings}.rs`. | Obsolete path |
| `onChangedPlayerEnergyStyle` and `setCharacterResourceStyle` always receive `2.0` for every class (line 36) | `hud_bridge::flash_feed` now sends `1.0` (`Force`), `2.0` (`Energy`), and `3.0` (`Focus`) for the player via `flash/sync.rs`, though `2.0` and `3.0` are inverted relative to `hsl_enums.rs` and NPC targets still hardcode `2.0`. | Partially superseded |
| Action bar accepts only slots `1..=12`, always sends `rangeEnum = 0.0` and `isQueued = false` (line 45) | `hud_bridge::flash_feed` and `flash/sync.rs` now evaluate full quickbar slots, live `maxRange` checks, `isQueued` from `play::queue::Queue`, `PROC_ABILITIES` highlights, and cooldown timers (`minRange` and `cooldown_charge` remain `0.0`). | Superseded |
| Ability queue window in `play/src/queue.rs` is hardcoded to `400 ms` (line 45) | `play::queue::Queue` defaults to `500 ms` (`crates/tuning/src/sets.rs`) and `combat_input::read_input` updates it live from `g.menu.gameplay.ability_queue_ms.min(1000)` (`crates/input/src/options.rs`). | Superseded |
| Defeat countdown and enemy respawn wait in `main.rs#L5977` are both hardcoded to `5,000 ms` (line 29) | Enemy respawn logic moved to `crates/viewer_combat/src/combat_input.rs` (`respawn_delay_ms`), using `PRACTICE_RESPAWN_MS` (`5,000 ms`) in practice arenas, `WORLD_MOB_RESPAWN_MS` (`360,000 ms`) on open-world encounters, and `None` on non-encounter mobs. | Partially superseded |
| `flash_feed` sends `level: 1` for every unit and displays `"You"` for the player (line 52) | `hud_bridge.rs` feeds dynamic player and enemy combat levels and resolves `g.foe_names`. Only non-combat `g.picked_npc` targets retain `level: 1`, hostile NPC subtitles retain `"Enemy"`, and `"You"` appears only in the defeat prompt. | Partially superseded |
| `swtor_prep::combat.rs` (`ThreatRules`, `guarded: 75`) runs combat threat and GCD rules (line 25) | `ThreatRules` in `swtor_prep/src/combat.rs` is unused dead code. Live threat runs in `sim::World::record_damage_threat` (`tank_stance: 250`, `Stat::Threat -250` via `auras.rs`) and `record_heal_threat`. | Obsolete runtime path |
| Hit roll skipping periodic ticks, crit preventing shield, and `1,500 ms` GCD in `100 ms` steps listed as placeholder hardcoding (lines 24, 25) | M2, M3, and M4 verified these match SWTOR combat rules, while uncovering the real bug that `sim::resolve::resolve` rolls Crit and Shield independently (`(1 - Crit) * Shield`) instead of a single `[0, 100%]` table. | Misclassified parity |
| Guard excludes buffs longer than `60,000 ms` via `loadout.rs` heuristic (line 44) | `swtor_world/src/auras.rs` now decodes `effAction_RedirectDamage` (`107`), while `arsenal::player_kit` restricts guards to `max_range_metres <= 0.0` (`GUARD_LONGEST_MS = 60_000` remains only as a legacy fallback in `combat.rs`). | Partially superseded |
| Class list hardcoded in `crates/flash_hud/src/lib.rs` lines `269 through 278` (line 35) | `flash_hud/src/lib.rs` lines `269 through 278` now hold panel fixup fields. Static class lists live in `input/src/options.rs`, `swtor_world/src/arsenal.rs`, and `openhero/src/{charselect,ccs}.rs`, alongside dynamic `ClassRoster::load` in `swtor_world/src/classes.rs`. | Obsolete citation |
| `sfx.rs` lists 7 `.tor` sound archives by hand and treats EPP triggers `12 \| 49 \| 65` as hit-timed sounds (line 88) | `swtor_world/src/sfx.rs` discovers `*_bnk_*.tor` archives dynamically via `discover_archives` (retaining `LOGIC_ARCHIVES` and `MEDIA_ARCHIVES` only as empty-directory fallbacks), and `12 \| 49 \| 65` EPP trigger filtering no longer exists in `swtor_world/src/`. | Superseded and internally contradicted |
| `crates/console` is pure generic infrastructure (line 103) | `crates/console/src/script.rs` now includes deterministic combat test hooks (`Arena`, `Tick`, `Dump`, `Ui`) inspected in M2. | Partially superseded |
| `physics/src/ragdoll/humanoid.rs` uses KOTOR bone names (line 71) | `humanoid.rs` defines `SWTOR_PLAN` for SWTOR humanoid skeletons (contradicting line 71 within line 15 of the same doc), though `physics::ragdoll` remains unwired from `openhero` and `viewer_bodies`. | Superseded inside `humanoid.rs` |
| `0.3 s` fallback hit delay in `main.rs#L1821-L1853` (line 69) | Hit timing and projectile flight now execute via `sim::World::land_flights`, `ProjectileOracle`, `fx/script.rs`, and `PendingImpactFlytext` (`1.5 s` UI timeout), while `viewer_bodies/src/driven.rs` orchestrates `Driver` and `SaberLocks`. | Superseded |
| Remaining hardcoded gaps (`Stats::PLAYER`, `armour_reduction` `240 * level + 800`, `Practice::default`, `NPC_WEAPON_SHARE = 0.1`, `standard_keys` `[2..7, 10]`, `FOE_GROUP_SIZE = 2`, `"treek"` anchor, `DEFAULT_PLAYER_MODEL` Vette, `BOUNTY_HUNTER_SHIP`, `SWTOR_LEASH_CM`, `SWTOR_PULL_DELAY_MS`, `NPC_SELF_HELP_THRESHOLD`, `OUT_OF_COMBAT_FOCUS_DRAIN`) | M2 through M7 confirmed `Stats::PLAYER`, `armour_reduction`, `Practice::default`, `NPC_WEAPON_SHARE`, `standard_keys`, `SWTOR_LEASH_CM`, `SWTOR_PULL_DELAY_MS`, `NPC_SELF_HELP_THRESHOLD`, and `OUT_OF_COMBAT_FOCUS_DRAIN` remain hardcoded. M8 directly confirmed `FOE_GROUP_SIZE = 2` (`openhero/src/config.rs`), `"treek"` anchor (`openhero/src/area_stream.rs`), `DEFAULT_PLAYER_MODEL` Vette (`viewer_bodies/src/lib.rs`), and `BOUNTY_HUNTER_SHIP` (`openhero/src/area_stream.rs`, `charselect.rs`) also remain hardcoded on `main`. | Confirmed still active |

### Reconciliation of `DATA-UNKNOWNS.md`

| Legacy Claim and Location | Current `main` State Verified in M2 through M8 | Reconciliation Status |
| --- | --- | --- |
| Body sections `"No reader at all"` and `"What is worth reading next"` claim `.charspec`, `.emt`, `.tex`, `.palette`, map notes, and UI XML lack readers (`DATA-UNKNOWNS.md` lines 85 through 131, 224 through 330, and 475 through 498) | The body contradicts the doc's own `2026-12-03` header banner. The `charspec`, `envmat`, `palette`, `mapnotes`, `ui_xml`, `animsettings`, `tex`, and VFX-excluded `.fxspec`/`.fxnode`/`.prt` readers exist in `crates/fmt_swtor/src/`, and `swtor_world::clips` plus `swtor_world::actions` consume `.charspec` files. | Superseded and self-contradictory |
| `"Music and sound effect streams"` claims the viewer cannot play `.wem` streams and has no music (lines 133 through 145 and 496) | `swtor_world::sfx` decodes loose `.wem` streams and `_bnk_` Wwise banks, `swtor_world::music` resolves area playlists and `encounter_music_for_cue`, and `viewer_music` plays zone and dialogue-ducked music. | Superseded |
| `SCPT` payload bytes are unreadable above offset `0x28` and `SDEF` pairing is unknown (lines 147 through 170, 491, and 497) | `fmt_swtor::scpt` decodes `SCPT` headers, strings, FNV-1a function hashes, GOM IDs, and `rpc_target` hashes (`M2`), though compiled script bodies remain unexecuted by `sim`. | Partially superseded |
| `"Abilities"` states `effBoolParams`, `effTimeIntervalParams`, `effFunctionTags`, and `effConditionName` are unread across `86,552` effects (lines 410 through 412) | `fmt_swtor::gom::effect` decodes `BOOL_PARAMS`, `TIME_PARAMS`, `CONDITION_NAME`, `SUB_EFFECTS`, `INITIALIZERS`, `TRIGGERS`, `CONDITIONS`, and `Actions` by numeric GOM field ID, leaving only `effStackLimitIsByCaster`, `effStackLimitIsByTag`, `effStackLimitRelevantTags`, `effStackLimitIsMultiTarget`, and `effIgnoreAlacrity` unread. | Superseded |
| `"A fight that ends"` lists `npcMaxLevel`, `npcLevelOffset`, `npcLevelScaling*`, `npcAggressive`, `spnEncounterAggroDelayMin`/`Max`, and `spnEncounterMusicCombatMain`/`Success` as unread (lines 404 through 409) | `fmt_swtor::gom::known` decodes `NPC_MAX_LEVEL` (`Npc::max_level`), `npcLevelOffset`, `npcLevelScalingMinLevel`, `npcLevelScalingMaxLevel`, `npcAggressive` (wired in `armory.rs`), `spnEncounterAggroDelayMin`, `spnEncounterAggroDelayMax`, `spnEncounterMusicCombatMain` (wired in `swtor_world::music`), and `spnEncounterMusicCombatSuccess`, leaving `npcLevelScalingByDifficulty` unread. | Partially superseded |
| `"Body and animation"` lists `npcIdleAnimationClass`, `npcTemplateVisualDataScaleAdjustment`, `nppMovementSoundsetOverride`, `nppSoundPackage`, `nppArmorSoundsetOverride`, `spnIdleAnimationIndices`, and `spnEntryAnimation` as unread (lines 395 through 400) | `fmt_swtor::gom::known` decodes `npcIdleAnimationClass`, `npcTemplateVisualDataScaleAdjustment`, `NppSoundsets::from_fields` (`NPP_SOUND_PACKAGE`, `NPP_ARMOR_SOUNDSET_OVERRIDE`, `NPP_MOVEMENT_SOUNDSET_OVERRIDE`), and `SpawnerAnim::from_fields` (`SPN_ENTRY_ANIMATION`, `SPN_IDLE_ANIMATION_INDICES`), though the `npp*` soundset and `spn*` idle/entry animation fields are not yet wired into live runtime playback. | Superseded at format layer |
| Deleted `flash_hud` `game.rs` path and partial XML consumption claims (lines 182 through 184 and 419 through 450) | The legacy `game.rs` module moved to `flash_hud/src/game/{mod,images,profiles,strings}.rs`, and `fmt_swtor::{aam,appearance_xml,ui_xml}`, `swtor_world::{appearance_script,clips,ui}`, and `flash_hud` consume `aam`, `Appearance`, and `GUIProfile` data broadly. | Partially superseded |
| Global census count of `155` mentioned vs `3,641` unmentioned GOM fields (lines 359 through 368) | The census was measured on `2026-12-02` and `2026-12-03` before `aura`, `classes`, `companions`, `encounter`, `patrols`, and `combat` additions. Re-measuring exact current counts requires mounting `/run/media/system/SSD2/`. | Stale baseline |

## Prioritized Implementation Roadmap

The roadmap below orders combat parity work across six phases by gameplay impact, cross-subsystem dependency order, and runtime verification readiness.

### Phase 1 Live Stat Pipeline, Combat Math, and GOM Schema Completeness

1. **Connect Equipped Gear and Derived Curves to `sim::Unit`.** Wire `PlayerInventory` item records (`itmEquipModStats`, equipped weapon min/max, shield specs, armor weights) through `swtor_world::combat::read_loadout`, `swtor_prep::stats::Curves::from_derived`, `swtor_prep::stats::sheet`, and `sim::resolve::stats_from_sheet` inside `crates/viewer_combat/src/armory.rs` (`arm_player`) and `crates/openhero/src/flash/panels_sync.rs`, replacing `Stats::PLAYER`, `pace: 100`, synthetic `player_weapon`, `arsenal::player_health`, and `sim::resolve::armour_reduction`'s level-50 formula (`240 * level + 800`).
2. **Fix Dynamic Damage, Roll 2 Table, Surge, and DamageType Parsing.** Store ability formula parameters (`coeff`, `min_share`, `max_share`, `amt_mod`, `damage_type`, weapon slots) in `crates/sim/src/lib.rs` (`AbilityDef`) instead of baking midpoint damage in `crates/swtor_combat_data/src/combat.rs`. Decode `DamageType` (`Kinetic`, `Energy`, `Internal`, `Elemental`) from effect records, gate `target.shield` on `s.damage_type.armour_applies()`, and merge Roll 2 Crit and Shield into one `[0, 100%]` roll in `crates/sim/src/resolve.rs`. Wire Critical Rating (`stat 156`) Surge scaling in `crates/swtor_prep/src/stats.rs`, and populate `char_stats::detail_fields` in `crates/openhero/src/flash/char_stats.rs`.
3. **Decode Missing GOM Combat Flags and Stacking Fields.** Add `ablIgnoreAlacrity`, `effIgnoreAlacrity`, `ablCanCastWhileMoving`, `ablRequiresGroundedCaster`, `ablUseableWhileStunned`, `ablUseableWhileSilenced`, `ablBreaksStealth`, `ablCooldownTimerSpecs`, `ablTargetArc`, `ablTargetArcOffset`, `ablGroundTargetReticuleRadius`, `ACTION_THREAT`, `P_KNOCKDOWN`, `effStackLimitIsByCaster`, `effStackLimitIsByTag`, `effStackLimitRelevantTags`, and `effStackLimitIsMultiTarget` to `crates/fmt_swtor/src/gom/{known,effect}.rs` and `crates/swtor_world/src/{abilities,combat,auras}.rs`.

### Phase 2 Ability Execution Legality, Conditions, Crowd Control, and Resolve

4. **Unify Effect RPN Condition Logic and Runtime Predicates.** Replace AND-only condition evaluation in `crates/swtor_combat_data/src/auras.rs` with `effPostfixElements` RPN evaluation matching `crates/swtor_combat_data/src/effect_program.rs`, and evaluate dynamic target/caster predicates (`InRange`, `IsInCombat`, `IsInCover`, `IsStealthed`, `IsDualWielding`, `IsAlive`, `IfPrimaryTarget`) at execution and tick time inside `crates/sim/src/`.
5. **Enforce Ability Targeting, Line of Sight, Cooldowns, Channels, and Facing.** Enforce `TargetRule` hostility and friendliness, `Collision::segment_blocked` (`crates/swtor_world/src/collision.rs`), single-target `ablTargetArc`, shared cooldown groups, `Aim::Ground` terrain reticle placement with `min_range`, channel end-of-interval tick timing (`Caster::start` in `crates/swtor_prep/src/combat.rs`), AoE healing expansion, `ablBreaksStealth` and `ablIgnoreAlacrity` checks, `combat_input::step` authoritative facing sync, and `ProjectileOracle`-aligned impact timing (`crates/sim/src/lib.rs`, `crates/openhero/src/{combat_input,target_ring}.rs`, `crates/viewer_fx/src/projectile_oracle.rs`).
6. **Complete Resolve, Boss Immunities, CC-Breakers, Cleanses, and `player_kit` Retention.** Fix `fill_resolve` and `tick_auras` in `crates/sim/src/aura.rs` (`25/s` pre-full drain, `5 s` grace plus `100/s` white-bar drain, overflow, mezzes, knockbacks/pulls, `50%` root-to-slow conversion, NPC Resolve), wire `u.staggerable = false` for Champions and Bosses in `crates/viewer_combat/src/armory.rs`, support `ablUseableWhileStunned` CC-breakers and 4-category cleanses (`Physical`, `Tech`, `Force`, `Mental`), and stop `crates/swtor_combat_data/src/arsenal.rs` (`player_kit`) from stripping `Guard`, cleanses, CC-breakers, mezzes, threat drops, and class buffs.

### Phase 3 Class Resources, Discipline Packages, Style Switching, and Consumables

7. **Separate Class Resource Mechanics, Secondary Stacks, and Flash Energy Styles.** Replace the 3-variant `Resource` enum in `crates/swtor_combat_data/src/arsenal.rs` to model `100` versus `600` Force, inverted `0..100` Heat, 12-Cell Trooper Ammo, 4-tier Alacrity-scaled regeneration in `crates/swtor_prep/src/combat.rs`, secondary stacks via `swtor_prep::combat::Stacks` (`Centering`, `Fury`, `Upper Hand`, `Tactical Advantage`, `Supercharge`, `Energy Lodes`), and exact `ENERGY_STYLE_*` codes (`1..9`) in `crates/openhero/src/hud_bridge.rs`.
8. **Wire Discipline `_mods`, `.utility`, Style Switching, Loadouts, and Consumables.** Load `.utility` and `_mods` `apc.*` packages in `crates/swtor_combat_data/src/arsenal.rs`, decode the `13` missing `ClassRecord` and `DisciplineRecord` fields in `crates/fmt_swtor/src/gom/known.rs`, set `Unit.tank_stance` on tank disciplines, key `Armory::player` by `advanced` class (`crates/viewer_combat/src/armory.rs`), fix cross-faction style filtering and `cmdCommitAdvancedClass` in `crates/openhero/src/flash/{discipline,commands}.rs`, populate full `PlayerContext` in `mission_reward.rs`, and implement Stims, Adrenals, Relics, Tacticals, and `90 s` once-per-fight Medpac lockouts (`crates/openhero/src/flash/inventory_ui.rs`).

### Phase 4 Enemy AI, Threat Mechanics, Encounters, and Companions

9. **Fix Aggro Tables, Distance Threat Thresholds, Threat Drops, and Reset Hygiene.** Load true `pkg.aggro.npc.*` radius and bring-a-friend settings, implement proximity chain pulls, enforce `110%` melee (`<= 4.0 m`) and `130%` ranged (`> 4.0 m`) aggro switch and taunt formulas in `crates/sim/src/ai.rs` and `crates/sim/src/lib.rs`, apply `Stat::Threat` and `tank_stance` to `record_heal_threat`, enforce `TAUNT_DAMAGE_CUT` on PvP players and periodic ticks, add threat-drop deeds, restore `chance_weight` (`1..=250`) ability weighting in `crates/swtor_combat_data/src/loadout.rs`, and scrub `threat`, `forced`, auras, and periodics on evade leashing and respawn (`crates/viewer_combat/src/combat_input.rs`).
10. **Implement Runtime Companion Spawning, Role AI, and Presence Scaling.** Implement `CompanionState`, role kit loading from `chrCompanionInfo_Prototype` (`crates/swtor_story/src/companions.rs`), `Presence` and Influence `1..50` scaling, autonomous Tank/DPS/Heal `CompanionBrain` (`crates/sim/src/ai.rs`), Hydra `Summon Companion` and `Grant Companion` handlers (`crates/viewer_area/src/hydra_runner.rs`), and Flash companion unit/action-bar sync (`crates/openhero/src/{hud_bridge,flash/sync}.rs`, `crates/flash_hud/src/ext/gets_general.rs`).

### Phase 5 Combat HUD Parity, Ragdoll Physics, Animation Graphs, Audio, and Space Combat

11. **Complete Scaleform Combat HUD Channels and Refusal Feedback.** Emit `onPlayerStaminaUpdate` and `onStaminaStatus` Resolve telemetry, center-screen refusal error banners and audio, live `cooldownCharge`/`minRange`/`isInUse`/alacrity-GCD quickslot flags, dynamic proc visuals, Focus Target / Party / Companion frames, `bwaui_deathwindow.gfx` timer and Medical Probe lockout gates, native Scaleform Flytext, in-game Chat Combat Log links, and Outfitter weapon-class checks (`crates/openhero/src/{hud_bridge,flash/sync,flash/death_window,flash/flytext_ui,flash/outfitter}.rs`, `crates/flash_hud/src/ext/gets_ability.rs`).
12. **Wire Ragdoll Physics, Blend Graphs, Combat Audio, Encounter Music, and Space Combat.** Connect `crates/physics/src/ragdoll/` (`SWTOR_PLAN`) to defeated actors in `crates/viewer_bodies/src/driven.rs`, evaluate `.mph` animation state parameters in `crates/swtor_physics/src/driver.rs`, wire `encounter_music_for_cue` (`crates/swtor_world/src/music.rs`) into `crates/viewer_music/src/lib.rs`, add Wwise `RTPC` curves, state and surface switches, priority voice-stealing, and audio occlusion in `crates/viewer_combat/src/armory.rs` and `crates/fmt_swtor/src/wwise.rs`, resolve live `.acb` combat bark triggers, and integrate `crates/flash_hud/src/space_overlay.rs` with rail-shooter and starfighter combat controllers.

### Phase 6 Live Install Verification Sweep

13. **Settle All `[UNVERIFIED]` Constants Against Mounted `.tor` Archives and Retail Captures.** Once `/run/media/system/SSD2/` is mounted, run `tor ability`, `tor loadout`, `tor combat`, `tor companions`, `tor scpt`, `examples/combat_census`, `examples/effect_tree`, and `examples/fields` alongside retail combat-log captures to resolve the `47` Open Uncertainties (`159` `[UNVERIFIED]` items) across level-80 stat divisors, armor formulas, Resolve overflow/drain curves, offhand weapon scalars, debuff cleanse tag IDs, `pkg.aggro.*` level scaling, and `ui_hud.swf` ActionScript handler layouts.
