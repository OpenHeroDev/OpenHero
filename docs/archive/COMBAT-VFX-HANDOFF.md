> This is an old handoff note, kept as a record. The current documents are [`COMBAT-VFX-REFERENCE.md`](../COMBAT-VFX-REFERENCE.md) and [`FX-PARITY-AUDIT.md`](../FX-PARITY-AUDIT.md).

# Combat Visual Effects Handoff

## Worktree and Build State

- **Worktree**: `../OpenHero-combat-vfx`
- **Branch**: `combat-visuals-complete` (branched from `main` at `883799b`; committed, not merged)
- **Incremental build**: Run `./scripts/viewer-quick.sh` from `../OpenHero-combat-vfx`. That script builds inside the `kjk-dev` distrobox container in 15 to 43 seconds without recompiling Bevy.
- **Launching the viewer**: Run `./target-box/release/openhero` directly on the host so it uses the NVIDIA RTX 3060 Vulkan driver. Launching inside `distrobox enter kjk-dev` falls back to `llvmpipe` and exits.
- **Unit tests**: Run `cargo test --release -p fmt_swtor -p swtor_world -- fx gom::epp actions sfx`. All 53 tests pass.
- **Reference specification**: Full SWTOR archive and binary census results are documented in `docs/COMBAT-VFX-REFERENCE.md`.
- **Diagnostic tools**: `crates/cli/examples/vfx_census.rs` re-runs the full archive census, and `crates/cli/examples/vfx_inspect.rs` inspects a single ability's resolved scripts and `.fxspec` nodes.

### Modified and New Files

- `crates/fmt_swtor/src/fxspec.rs` — Fixed curve interpolation (`I`/`O`/`H`), curve loop modes and periods (`O`/`L`/`P` plus `;seconds`), `FxFollower` field names, projector target flags (`_fxProjectOnModelsInFxOnly`, `_fxProjectOnCharacters`, `_fxProjectOnCaster`, `_fxProjectOnTarget`), and missing fields on emitters, lights, lightning, models, projectors, arcs, and sounds.
- `crates/fmt_swtor/src/gom/epp.rs` — Added all 27 `effAppAction_*` command kinds, all 123 `effAppParam_*` keys, all 43 `effAppCondition_*` step conditions, all 19 `effAppActor_*` roles, and all 13 `effAppImplicitVar_*` dynamic bindings from `client.gom`.
- `crates/swtor_combat_data/src/actions.rs` — Preserved `step_conditions` and `stop_effects` on `ScriptPlays`.
- `crates/swtor_world/src/sfx.rs` — Added `_fxAudioStartEvent` reading and stopped skipping numeric `.fxspec` names.
- `crates/swtor_combat_data/src/fx.rs` — Added all 17 `FxTrigger` variants, `apply_implicit_bindings`, multi-hop `.EmitSpec` chaining, scalar and capsule radius parsing, neutral buoyancy (`1.0`) conversion to `(raw - 1.0) * 9.81`, `_fxTintColor` multiplication into `.DiffuseColor`, `fmt_swtor::mat::install_path` material lookup, and `project_on_world` filtering against FX-model-only and character-only projectors.
- `crates/viewer_bodies/src/fx.rs` — Fixed additive RGB fade scaling for `AlphaMode::Add` across billboards, models, projectors, and lightning. Fixed `FxTrail` age-based fading, `FxBillboard` follow displacement integration, `has_unfired_stop_or_timeout` key prefixes, `trigger_matches` default source matching, `FxTimerType::NeverFire` and `ONFXTICK` re-firing, `ActiveTransformer` cycle counts, `ActiveMover` forward fallback and arrival position caching, `StartAttacher` same-frame and detach support, `StopNode` cleanup, `is_ground_bone` foot-bone filtering, `build_debris_picks` grouping, and `owner_caster` channel cancellation.
- `crates/viewer_fx/src/soft_particle.wgsl` — Wired `SoftParticle_Sharpness` contrast exponent.
- `crates/openhero/src/main.rs` — Added `step_passes` condition filtering, `role_default_bone` fallbacks, `apply_implicit_bindings`, effect-sourced `epp.*` routing to `fx_hit`, bone-aware FX deduplication, `Event::Interrupted` channel cancellation, and `Event::Healed` impact FX cues.

---

## Completed Follow-Up Items (2026-12-05)

All 17 Priority 1 and Priority 2 items from the archive diff have now been implemented on `combat-visuals-complete`:

1. **Per-particle random range sampling** — Added `Range::sample` (supporting HeroEngine `bias`) and `Range::map` in `fmt_swtor::fxspec`, stored full ranges on `ResolvedEmitter` (`.InitialRotation2D`, `.DeltaRotation2D`, `.LifeSpan`, `.InitialParticleVelocity`, `.Trajectory`, `.NumberToEmit`), and sampled them per particle with a deterministic hash seed in both burst and continuous emitters.
2. **Animated `.XScale2D` and `.YScale2D` curves** — Stored full `Curve<f32>` curves on `ResolvedEmitter` and `FxBillboard` and evaluated both axes every frame in `step_fx`.
3. **Lightning UV scrolling and bloom tier** — Wired `uv_scroll_rate` and `bloom_boost` (mapped from `_fxBloomMode`) through `ResolvedLightning` and `FxBeam`, scrolling `mat.uv_transform` along V each frame.
4. **`FxTransformArc` target overrides** — Wired `target_loc`, `target_loc_node`, `target_loc_bone`, and `target_offset` into `ResolvedArc` and `ActionKind::StartArc`.
5. **`.InitialRotation3D` for `GRANNY` 3D mesh bursts** — Parsed per-axis degree ranges in `swtor_world::fx` and applied sampled starting rotations to each `GRANNY` piece in `spawn_model_node`.
6. **Model fade-in and fade-out curves** — Wired `FxModel.fade_in` and `fade_out` (gated by `how_to_start`/`how_to_stop`) into `ResolvedModel` and converted them into `FxTimedMesh` fade curves.
7. **Remaining `FxTrigger` events** — Emitted `TransformStart`, `TransformStop`, `TransformReverse`, `TransformRepeat`, `TransformArcApex` (at `u >= 0.5`), `ModelFaderRepeat`, `ModelFaderReverse`, and `Expired` in `step_fx_instances`.
8. **`.UseSoftParticles` boolean gate** — Disabled soft-particle depth fading whenever `.UseSoftParticles=false`.
9. **`_fxUseHue` XML gate** — Parsed `_fxUseHue` on `FxEmitter` and combined it with `.UseParticleHueing`.
10. **Spot lights** — Wired `inner_angle` and `outer_angle` into `ResolvedLight`, spawned Bevy `SpotLight` when `is_spot` is true, and updated both `PointLight` and `SpotLight` intensities in `step_fx`.
11. **Transformer reverse curves and extra curve shapes** — Added `TransformCurve` (`Linear`, `EaseIn`, `EaseOut`, `Smooth`, `Square`, `InvSquare`, `Twist`, `Hold`) and `_trUseOneReverseCurve`/`_trReverseCurveType` support in `ActiveTransformer` and `ActiveFader`.
12. **`FxFollower` 3-axis movement speed and rotation speed** — Passed `move_speed` and `rotation_speed` into `ResolvedDummy` and `ActiveMover`, stepping per axis and slerping rotation at `rotation_speed`.
13. **`_fxStartTick` and `_fxStopTick`** — Parsed both fields across all XML node lists, tracked `tick_count` on `FxInstance`, and filtered `OnFxTick` triggers against the requested tick number.
14. **`epp` `StopFx` (`COMMAND_KIND = 11`)** — Matched `script.stop_effects` handles against `PlayFx.handle` in `openhero/src/main.rs` and capped `FxInstance.max_age` via `ResolvedFx.stop_after`.
15. **Cast-time implicit bindings and clip length** — Replaced the hardcoded `0.6 s` `on_appearance_end` delay with actual `.jba` clip length (`clip_length`), and resolved `ServerTravelTime` and weapon crystal color at cast time in `step_fx_instances` using live caster-to-target distance and equipped `SaberBlade` color.
16. **Burst caps and attached UVSPACE rim lights** — Raised burst caps from `12 / 8 / 4` to `24 / 12 / 8`, scaled `UVSPACE`/character rim `PointLight` intensity by `p.color_intensity`, and attached it to the target joint so it tracks moving combatants.
17. **Minor rendering flags** — Wired `_fxDrawOrder`, `.DepthBias`, `.BackFace`, `.AlphaFalloff`, `.FarAlphaFalloff`, `.CollisionResponse` (`Bounce`/`Stop`/`Die`), and `_fxCollidable` into `ResolvedEmitter` and `FxBillboard`.

### Final Census Coverage (2026-12-05)

- `_FxSpec` list fields: `512` of `722` handled (`0` non-constant, non-runtime fields remain across all `22,595` `.fxspec` files, and `0` unreferenced parsed XML fields remain). All four unused top-level lists (`_fxAnimationCmdList`, `_fxFlareList`, `_fxMirrorList`, and `_fxZapList`) are empty in `100%` of archive files.
- `.prt` properties: `150` of `152` handled across all `36,804` `.prt` files. The only `2` remaining keys are editor metadata (`.Folder` and `.Name`).
- `epp.*` scripts: `SET_VAR` (`21`) variable substitution into `KEY_FX_VAR_PARAMS` (`43`), `projectileStartOffset` (`78`), `projectileTrajectory` (`48`), `is_looping` (`30`), `fxPriority` (`85`), `fxChannel` (`86`), and all combat `@PARAM` aliases are wired.

### Still Pending

- Interactive visual verification in the viewer (`./target-box/release/openhero`) on Tatooine Canyon and ship interiors.
- True mesh-projected decal shaders for `UVSPACE` / character-only projectors (currently approximated by the attached `PointLight` rim flash).

## Verified Unit Rules (Do Not Regress)

- `.Buoyancy` neutral is `1.0` in HeroEngine, not `0.0`. Convert via `(raw - 1.0) * 9.81`.
- `.InitialRotation2D` is authored in degrees. `.DeltaRotation2D`, `.DeltaRotation3D`, and projector `_fxAnimatedRotation` are authored in radians or radians per second.
- `.TrailColor1` and `.TrailColor2` are the fading tail (alpha `0`). `.TrailColor3` and `.TrailColor4` are the bright head (alpha `0.5` to `1.0`).
- Bevy's `AlphaMode::Add` ignores `base_color.a`, so additive materials must multiply their RGB channels by fade.
- Bevy's `StandardMaterial` with `unlit: true` ignores `emissive`, so HDR glow multipliers must go into `base_color` RGB.
