# OpenHero Ground Combat Parity Plan

This directory holds the machine-readable engineering plan for bringing OpenHero's ground-combat gameplay into parity with Star Wars The Old Republic. It translates every non-VFX, ground-combat finding from the six subsystem audits into a dependency-ordered graph of phases and implementable work packages.

## Files in This Directory

- `plan.json` stores the full parity plan, including 6 phases, 40 work packages, 229 in-scope ground-combat findings, and 11 explicitly excluded findings.
- `plan.schema.json` defines the Draft 2020-12 JSON Schema that enforces structure, ID formats, status enums, and required fields on `plan.json`.
- `validate.py` verifies schema compliance, complete coverage of all 240 audit findings, acyclic dependency graphs, bidirectional links, on-disk existence of every cited Rust file, and clean-room rules.

## Scope and Exclusions

The plan covers all ground-combat gameplay systems across ability execution, stats and combat math, auras and crowd control, classes and resources, enemy AI and threat, and combat UI, animation, and audio. Visual effects rendering pipelines remain outside the audit scope. Space Combat (`AE-M10` and `UI-M05`) and Companion gameplay systems (`AI-M17` through `AI-M23`, `AI-U11`, and `UI-M02`) are recorded under `excluded_findings` with explicit `out_of_scope_space_combat` or `out_of_scope_companions` tags so all 240 audit items remain accounted for.

## Identifier Conventions

- Phase identifiers run from `P1` through `P6`.
- Work package identifiers follow `WP-<phase>.<index>`, such as `WP-1.1` through `WP-6.5`.
- Finding identifiers use a two-letter subsystem prefix (`AE`, `SM`, `AC`, `CR`, `AI`, or `UI`), a single-letter kind code (`D` for divergence, `M` for missing feature, or `U` for open uncertainty), and a two-digit index, such as `AE-D01` or `SM-U12`.

## Status Lifecycle

Work packages use `not_started`, `blocked_ssd2`, `in_progress`, `implemented`, and `verified`. Findings use `open`, `blocked_ssd2`, `in_progress`, and `resolved`. Items marked `blocked_ssd2` require mounting the retail installation at `/run/media/system/SSD2/` or capturing live retail combat logs before final verification.

## Phase 1 Status

Phase 1 is complete as of 2026-12-16. All seven of its work packages, WP-1.1 through WP-1.7, are marked `implemented`. None is marked `verified`, because none has been compared with combat in the live game yet.

Phase 1 resolved 21 findings: `SM-D01`, `SM-D03` through `SM-D10`, `SM-D15`, `SM-D16`, `SM-D17`, `SM-M01`, `SM-M04`, `SM-M11`, `SM-M12`, `SM-M13`, `CR-D18`, `CR-M04`, `AI-D08` and `AI-D16`.

Ten findings are partly done and marked `in_progress`:

- `AE-D04`, `AE-M03`, `AE-M04`, `AE-M05`, `SM-M03`, `AC-D05` and `AC-M06` are decoded from the game data and carried onto the combat definitions, but the combat does not act on them yet. Work packages WP-2.2, WP-2.3, WP-2.5 and WP-2.9 cover acting on several of them.
- `SM-D02` is partly done. A player's attacks use the weapon their class kit strikes with at their level, not the weapon in their inventory's main-hand slot.
- `SM-D13` is partly done. The character sheet's Details window shows the player's real ratings, but the sheet's fallback health of 52,295 is unchanged.
- `SM-D14` is partly done. Enemy defense now comes from the emulator's captured enemies, but enemy armor still uses one fixed armor weight and quality for every enemy.

Six findings are still `open` and carry over to later work:

- `SM-D12`: item tooltips do not yet show a shield generator's shield chance and absorption, and the starter off-hand icon is unchanged.
- `SM-M02`: the stats in an item's modifications (armorings, mods and enhancements) are not read.
- `SM-M08`: level sync and planetary stat caps are not applied.
- `SM-M09`: legacy and companion stat bonuses are not applied.
- `SM-M10`: the rating curves between levels 51 and 79 still use the nearer of the level 50 and level 75 sets when the game data has no row.
- `SM-M14` and `SM-M15`: the damage-type mitigation breakdown, guild perks and class buffs are not done.

Phase 1 also left these known gaps, which no finding names:

- The 15 story mode flashpoints that lower boss health are still written into the code, not read from the game's difficulty data.
- Soresu Form, Ion Cell and Ion Gas Cylinder raise armor rating by 61.5%. The combat applies that 61.5% to damage reduction instead, which gives too much.
- A tank stance triples threat, as the stances' own tooltips say ("threat generation by 200%"). WP-1.7's description gives 2 times, which the game data contradicts.

## Validation Command

Run the validation script from any working directory to check all invariants before and after updating `plan.json`:

```bash
python3 "/run/media/system/HD2/working files/OpenHero/docs/combat-parity-plan/validate.py"
```
