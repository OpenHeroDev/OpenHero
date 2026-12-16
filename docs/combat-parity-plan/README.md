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

## Validation Command

Run the validation script from any working directory to check all invariants before and after updating `plan.json`:

```bash
python3 "/run/media/system/HD2/working files/OpenHero/docs/combat-parity-plan/validate.py"
```
