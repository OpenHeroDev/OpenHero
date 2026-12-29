# Stats and Math Combat Parity Audit
> This is a record, not the current state. The audit was made by 16 December 2026. Source paths were updated after the crates were split, and line numbers are from the audit date. [The parity plan](combat-parity-plan/README.md) lists the status of each `SM` finding: 38 are resolved in code, 6 wait for a game install. Current docs: [Status](STATUS.md), [How combat and movement work](GAMEPLAY.md).
## Scope and Inspected Modules

This audit documents the stats, combat formulas, mitigation matrices, gear modifiers, consumables, level scaling, and enemy rank multipliers in OpenHero relative to Star Wars The Old Republic 7.x.
No live game archives or retail client executables were accessible on the unmounted `SSD2` volume during this inspection.
Every Star Wars The Old Republic reference rule comes from the local raw binary consolidation baseline, local repository design notes, local schema census artifacts, emulator cross-reference records, and published 7.x theorycrafting guides.
Server-side constants that have not been verified against live level 80 archives or retail server traffic carry the `[UNVERIFIED]` tag.
Presentation rendering and visual systems are outside the scope of this audit.

### Inspected Primary Rust Modules

| Crate | File Path | Inspected Responsibilities |
| --- | --- | --- |
| `sim` | `crates/sim/src/resolve.rs` | Hit resolution rolls, armor formula, ability damage and healing math, and `Stats` defaults |
| `swtor_prep` | `crates/swtor_prep/src/stats.rs` | Legacy adapter helpers, `diminishing` curve math, `Curves`, `Ratings`, and `Sheet` derivation |
| `swtor_world` | `crates/swtor_combat_data/src/combat.rs` | Archive combat table loading, loadout stat summing, ability damage conversion, and `sim_guard` |
| `openhero` | `crates/openhero/src/flash/char_stats.rs` | Character Sheet block math, tooltips, and `as.VariablesPlayer` detail field emission |
| `openhero` | `crates/openhero/src/flash/bevy_char_sheet.rs` | Native Bevy Character Sheet fallback formulas and UI panel synchronization |
| `openhero` | `crates/openhero/src/flash/inventory_ui.rs` | Equipment slots, armor rating totals, weapon tooltip damage lookups, and consumable healing |

### Inspected Secondary Rust Modules

| Crate | File Path | Inspected Responsibilities |
| --- | --- | --- |
| `sim` | `crates/sim/src/lib.rs` | Simulation tick execution, `Unit` state, global cooldown pacing, cast resolution, and `resolve` call sites |
| `sim` | `crates/sim/src/aura.rs` | `effective_stats`, damage and heal aura multipliers, absorb bubbles, damage reflection, and crowd-control resolve |
| `sim` | `crates/sim/src/tuning.rs` | Hardcoded tuning constants for enemy armor, glance damage reduction, and out-of-combat recovery |
| `sim` | `crates/sim/src/demo.rs` | Practice arena placeholder unit stats and hardcoded ability definitions |
| `sim` | `crates/sim/src/tests.rs` | Unit tests covering hit rolls, critical heals, sheet bonus propagation, alacrity GCD steps, and threat |
| `swtor_prep` | `crates/swtor_prep/src/lib.rs` | Crate module exports for combat, stats, and format re-exports |
| `swtor_prep` | `crates/swtor_prep/src/combat.rs` | `paced`, `paced_by`, `gcd_with_alacrity`, `gcd_at_pace`, `per_tick`, `spread`, `Pool`, and `ThreatRules` |
| `swtor_world` | `crates/swtor_world/src/lib.rs` | World data module exports |
| `swtor_world` | `crates/swtor_combat_data/src/abilities.rs` | Ability record parsing, damage and heal action extraction, and localized tooltip string formatting |
| `swtor_world` | `crates/swtor_combat_data/src/effect_program.rs` | Sub-effect program conditions, triggers, and action tree model |
| `swtor_world` | `crates/swtor_combat_data/src/classes.rs` | Base class, advanced class, and discipline metadata definitions |
| `swtor_world` | `crates/swtor_combat_data/src/loadout.rs` | Ability package reading, talent extraction, and enemy package selection |
| `swtor_world` | `crates/swtor_combat_data/src/arsenal.rs` | `Practice` defaults, player kit building, `player_health`, `npc_health`, `story_mode_hp_scale`, and `npc_fight` |
| `openhero` | `crates/openhero/src/main.rs` | Bevy system schedule connecting experience, `follow_player_level`, combat input, and HUD panels |
| `openhero` | `crates/openhero/src/config.rs` | Game defaults (`player_level: 1`, `stats_level: 0`), `weapon_record` selection, and loadout state |
| `openhero` | `crates/viewer_combat/src/combat_input.rs` | Ability cache resolution, combat hit dispatch, and kill experience awards |
| `openhero` | `crates/viewer_combat/src/armory.rs` | `Armory` resource loading, `sync_player_armor`, `arm_player`, `follow_player_level`, and enemy spawning |
| `openhero` | `crates/openhero/src/experience.rs` | Saved character level loading, experience grants, and level-up progression |
| `openhero` | `crates/openhero/src/control.rs` | Debug socket telemetry exporting `max_hp` (`build_state_json`) and `reset_cooldowns` HP/resource refills |
| `openhero` | `crates/openhero/src/harness.rs` | Automated console state synchronization, screenshot cadence, and test harness triggers (no stat math) |
| `openhero` | `crates/viewer_area/src/hydra_runner.rs` | Timed Hydra script execution for travel, fades, quests, and placeables (no stat math) |
| `openhero` | `crates/openhero/src/object_scripts.rs` | Placeable object script trigger dispatch (no stat math) |
| `openhero` | `crates/openhero/src/flash/panels_sync.rs` | Frame-by-frame bridge syncing inventory armor and `char_stats` values into Scaleform |
| `openhero` | `crates/openhero/src/flash/sync.rs` | Character cast bar and system message Scaleform argument builders |
| `flash_hud` | `crates/flash_hud/src/ext/gets_character.rs` | Scaleform queries for Character Sheet summary blocks and 15 equipment slots |
| `flash_hud` | `crates/flash_hud/src/ext/gets_item.rs` | Scaleform queries for item damage, armor, shield stats, and consumable descriptions |
| `fmt_swtor` | `crates/fmt_swtor/src/gom/known.rs` | Binary field parsers for `StandardTable`, `ShieldTable`, `WeaponTable`, `ArmorTable`, `DerivedStats`, and `ItemRecord` |
| `cli` | `crates/cli/examples/combat_census.rs` | Archive census scanner for ability opcodes, triggers, filters, conditions, and stat IDs |

### Inspected Reference Documents and Data Files

| Artifact Path | Verified Contribution |
| --- | --- |
| `swtor-binary-notes/COMBAT-GAMEPLAY-BINARY-REFERENCE.md` | Raw client engine versus server split, 7.x combat mechanics, GOM schema summary, and unverified gap list |
| `OpenHero/docs/REFERENCES.md` | Verified `cbtStandard*` table behaviors, coefficient sets, and rating formula shape |
| `OpenHero/docs/EMULATOR-CROSS-REFERENCE.md` | Cross-check of client schema IDs against `swtor-dx12-emu` server rules and captured retail fights |
| `OpenHero/docs/NPC-STATS-RECONSTRUCTION-DESIGN.md` | Enemy health, armor, avoidance, and rank scaling design plan |
| `OpenHero/docs/PROGRESSION-CURVES-DESIGN.md` | Player leveling, diminishing returns, and item stat progression design plan |
| `OpenHero/docs/HARDCODED-GAMEPLAY-AUDIT.md` | Inventory of placeholder combat tables and hardcoded fallback numbers across OpenHero |
| `OpenHero/data/combat/practice.txt` | Default practice combat settings (`level 75`, `player_health 52295`, rank multipliers) |
| `OpenHero/data/combat/standard_keys.txt` | Assumed mapping from `cbtStandardDamageInfo` keys `2..7` and `10` to NPC ranks and the player |
| `OpenHero/data/combat/loadout.txt` | Ten-slot item rating 344 DPS gear list used only by the CLI inspection path |

## SWTOR Reference Rules

All gameplay math, roll resolution, rating conversion, and level scaling execute on the game server and inside compiled client scripts rather than in native client graphics code (`COMBAT-GAMEPLAY-BINARY-REFERENCE.md`).
Client archives supply lookup tables (`cbtStandardDamageInfo`, `cbtStandardHealingInfo`, `cbtArmorPerLevel`, `cbtShieldPerLevel`, `cbtWeaponPerLevelPrototype`, `cbtWeaponPrototype`, `cbtStandardRatingInfo`, `modDerivedStatMappingList`, `modDerivedStatModifiersList`, and `modStatData`) that both tooltips and server combat math depend upon.

### Base Stats and Primary Stats

An ungeared character starts with `100%` special-ability Accuracy (`90%` basic weapon attack Accuracy `[UNVERIFIED]`), `5%` Critical Chance, `+50%` Critical Multiplier (Surge), `5%` Defense Chance against Melee and Ranged attacks, `0%` Force and Tech Resistance `[UNVERIFIED]`, `0%` Shield Chance without an equipped Shield Generator offhand, and `0%` Absorb (`COMBAT-GAMEPLAY-BINARY-REFERENCE.md`, `REFERENCES.md`, `swtor_prep/src/stats.rs`).
Legacy companion story completion rewards add `+1%` Accuracy, `+1%` Critical Chance, `+1%` Critical Multiplier, `+1%` Maximum Health, and `+1%` Healing Received across the account (`COMBAT-GAMEPLAY-BINARY-REFERENCE.md`).

Star Wars The Old Republic 7.x defines three primary attributes (`Endurance`, `Mastery`, and `Presence`) whose conversion rates are linear rather than asymptotic (`REFERENCES.md`, published 7.x guides).

| Primary Stat | Affected Outputs | Level 80 Conversion Rule | Status |
| --- | --- | --- | --- |
| `Endurance` | Maximum Health | Each point of Endurance adds `14.0` HP at levels 75 through 80 on top of class/level base health (plus `10.0` HP/point at level 50) | Verified for level 75 `modDerivedStatModifiersList`. Tank discipline endurance percent multipliers are `[UNVERIFIED]`. |
| `Mastery` | Bonus Damage, Bonus Healing, Critical Chance | Adds `0.20` Bonus Damage and `0.14` Bonus Healing per point, plus diminishing-returns Critical Chance (`stat 414` feeding melee/ranged/force/tech crit) | Linear coefficients are verified in `REFERENCES.md`. Level 80 crit divisor is `[UNVERIFIED]`. |
| `Presence` | Companion stats | Increases companion maximum health, companion damage, and companion healing | Companion-only stat. Exact per-point multiplier in 7.x is `[UNVERIFIED]`. |

### Secondary and Tertiary Stats

Gear modifications (`itmEquipModStats` and `modStatData`), stims, adrenals, and buffs supply secondary linear power stats alongside diminishing-returns tertiary stats.

| Stat Category | Game Stat Name | Linear or Asymptotic Behavior | Purpose |
| --- | --- | --- | --- |
| Secondary Offense | `Power`, `Force Power`, `Tech Power` | Linear (`+0.23` Bonus Damage and `+0.17` Bonus Healing per point) | Increases ability damage and healing directly (`REFERENCES.md`) |
| Primary Weapon Stat | `Damage Min` and `Damage Max` | Linear range from `cbtWeaponPerLevelPrototype` | Supplies base weapon roll for Melee and Ranged attacks |
| Primary Armor Stat | `Armor Rating` | Asymptotic against attacker level | Reduces incoming Kinetic and Energy damage |
| Offensive Tertiary | `Accuracy Rating` (`stat 154`) | Diminishing returns (`C = 30`) | Offsets target Defense and Resistance so `110%` eliminates boss `10%` Defense in PvE |
| Offensive Tertiary | `Critical Rating` (`stat 156`) | Diminishing returns (`C = 30`) | Increases both Critical Chance and Critical Multiplier (`Surge`) since Patch 4.0 merged Surge into Critical Rating |
| Offensive Tertiary | `Alacrity Rating` (`stat 255`) | Diminishing returns (`C = 30`) | Speeds up casts, channels, cooldowns, DoT intervals, resource regen, and stepped GCD tiers |
| Defensive Tertiary | `Defense Rating` (`stat 163`) | Diminishing returns (`C = 30`) | Increases chance to parry or deflect Melee and Ranged attacks |
| Defensive Tertiary | `Shield Rating` (`stat 128`) | Diminishing returns (`C = 50`) | Increases chance to trigger an equipped offhand Shield Generator (`cbtShieldPerLevel` provides `5%` base chance) |
| Defensive Tertiary | `Absorb Rating` (`stat 160`) | Diminishing returns (`C = 50`) | Increases share of damage prevented on a shielded hit (`cbtShieldPerLevel` provides `15%`, `18%`, or `20%` base absorb by tier) |

### Diminishing Returns Curves and Armor Mitigation

Every percentage rating stat (`Accuracy`, `Critical`, `Mastery Crit`, `Alacrity`, `Defense`, `Shield`, and `Absorb`) converts rating `R` at character level `L` using the exponential asymptotic curve documented in `REFERENCES.md` and `modDerivedStatModifiersList`.

```
Percentage = 100 * C * (1 - (1 - 0.01 / C) ^ (R / (L * D)))
```

In this equation `C` is the fractional asymptotic cap (`0.3` for `30%`, `0.5` for `50%`, `0.2` for `20%`), and `D` is the rating divisor per level.
Community theorycrafting and `swtor_prep/src/stats.rs` establish level 50, level 75, and level 80 parameter sets (`COMBAT-GAMEPLAY-BINARY-REFERENCE.md`, `REFERENCES.md`).
At level 80, setting `C = 0.30` and `D = 3.20` yields `9.002%` Accuracy at `2,694` rating (reaching `110.002%` PvE Accuracy with the `1%` companion story bonus), `7.145%` Alacrity at `2,054` rating (clearing the `7.143%` threshold for a `1.4`-second GCD), `7.502%` Alacrity at `2,173` rating, and `15.386%` Alacrity at `5,431` rating (clearing the `15.385%` threshold for a `1.3`-second GCD).

| Stat Curve | Level 50 `(C, D)` | Level 75 `(C, D)` | Level 80 `(C, D)` | Notes |
| --- | --- | --- | --- | --- |
| `Accuracy` (`154`) | `(0.30, 0.55)` | `(0.30, 2.015)` | `(0.30, 3.20)` | At `L = 80`, `2,694` rating produces `9.002%` above `100%` base, totaling `110.002%` with the `1%` companion bonus (`[UNVERIFIED]` against live level-80 `modDerivedStatModifiersList`) |
| `Critical` (`156`) | `(0.30, 0.45)` | `(0.30, 1.503)` | `(0.30, [UNVERIFIED])` | Feeds both Critical Chance and Critical Multiplier (`Surge`) in 7.x with `C = 0.30` (`[UNVERIFIED]` exact level-80 divisor) |
| `Mastery Crit` (`414`) | `(0.30, 2.50)` | `(0.20, 8.430)` | `(0.20, [UNVERIFIED])` | Separate `0.20` cap curve verified at level 75 (`[UNVERIFIED]` exact level-80 cap and divisor) |
| `Alacrity` (`255`) | `(0.30, 0.55)` | `(0.30, 2.015)` | `(0.30, 3.20)` | At `L = 80`, `2,054` rating yields `7.145%`, `2,173` rating yields `7.502%`, and `5,431` rating yields `15.386%` (`swtor_prep/src/stats.rs:769`) |
| `Defense` (`163`) | `(0.30, 0.55)` | `(0.30, 2.125)` | `(0.30, [UNVERIFIED])` | `C = 0.30` asymptotic cap while the exact level-80 `D` divisor remains `[UNVERIFIED]` |
| `Shield` (`128`) | `(0.50, 0.32)` | `(0.50, 1.279)` | `(0.50, [UNVERIFIED])` | Requires a Shield Generator in the offhand slot (`C = 0.50` cap, level-80 `D` divisor `[UNVERIFIED]`) |
| `Absorb` (`160`) | `(0.50, 0.18)` | `(0.50, 1.066)` | `(0.50, [UNVERIFIED])` | Scales absorb share on shielded hits (`C = 0.50` cap, level-80 `D` divisor `[UNVERIFIED]`) |

Armor Damage Reduction (`DR_armor`) mitigates only `Kinetic` and `Energy` damage (`COMBAT-GAMEPLAY-BINARY-REFERENCE.md`).

```
DR_armor = ArmorRating / (ArmorRating + ArmourPerLevel * Level + ArmourConstant)
```

Original level 50 formulas used `240 * Level + 800`, later 6.x level 75 curves used `0 * Level + 26975.0` (verified in `swtor_prep/src/stats.rs`), and 7.x theorycrafting reports `55 * AttackerLevel + Constant` at level 80 (`[UNVERIFIED]` exact level 80 `Constant` and `cbtArmorPerLevel` mapping).
Passive and cooldown percentage Damage Reduction modifiers stack additively with `DR_armor` for `Kinetic` and `Energy`, while `Internal` and `Elemental` damage check only flat `Internal`/`Elemental` Damage Reduction (`DR_IE`).

### Combat Resolution Rolls and Mitigation Matrix

SWTOR resolves incoming attacks through a sequential two-roll system rather than a single combined miss-crit-shield-hit table (`COMBAT-GAMEPLAY-BINARY-REFERENCE.md`, `EMULATOR-CROSS-REFERENCE.md`).

1. **Roll 1 (Hit versus Avoidance).** Attacker Accuracy compares against defender Defense (for `Melee` and `Ranged` weapon attacks, `5%` base Defense for players and standard mobs, `10%` for Operations bosses) or defender Resistance (for `Force` and `Tech` attacks, `0%` base Resistance `[UNVERIFIED]`). Excess Accuracy above `100%` subtracts linearly from Defense or Resistance, so `110%` Accuracy reduces a boss's `10%` Defense to `0%`. An avoided Roll 1 produces `Miss`, `Parry`, `Deflect`, `Dodge`, or `Resist` (`effResult` `30`, `31`, `53`, `62`, `3`) and deals `0` damage.
2. **Roll 2 (Critical versus Shield).** On attacks that land, Roll 2 evaluates Critical Chance against Shield Chance on a unified `[0, 100%]` outcome space in standard PvE where `Crit` pushes `Shield` off the table only when `Crit% + Shield% > 100%`. PvP Patch 5.9.2 adjusted crit-versus-shield interaction (`[UNVERIFIED]` exact server roll order). A hit cannot both Critical and Shield in PvE. If a hit Crits, it deals `Damage * (1 + 0.50 + SurgeBonus)`. If a hit Shields, it deals `Damage * (1 - Absorb%)`.
3. **Post-roll Mitigation.** Unavoided damage multiplies by `(1 - ArmorDR - FlatDR)` for `Kinetic` and `Energy` damage, or `(1 - FlatDR)` for `Internal` and `Elemental` damage, then passes through Guard transfer (`5%` DR in all content plus `50%` PvP transfer) and Absorb shields (`effAction_AbsorbDamage`).

Since Game Update 2.0, the attack-type versus damage-type mitigation matrix separates avoidance checks (`AttackType`) from Armor and Shield eligibility (`DamageType`).

| Attack Type | Damage Type | Accuracy versus Defense/Resist | Shieldable (Post-2.0) | Armor Applies |
| --- | --- | --- | --- | --- |
| `Melee` | `Kinetic` or `Energy` | Accuracy vs `Defense` | Yes | Yes |
| `Melee` | `Internal` or `Elemental` | Accuracy vs `Defense` | No | No |
| `Ranged` | `Kinetic` or `Energy` | Accuracy vs `Defense` | Yes | Yes |
| `Ranged` | `Internal` or `Elemental` | Accuracy vs `Defense` | No | No |
| `Force` | `Kinetic` or `Energy` | Accuracy vs `Resist` | Yes | Yes |
| `Force` | `Internal` or `Elemental` | Accuracy vs `Resist` | No | No |
| `Tech` | `Kinetic` or `Energy` | Accuracy vs `Resist` | Yes | Yes |
| `Tech` | `Internal` or `Elemental` | Accuracy vs `Resist` | No | No |

### Offhand and Dual-Wield Rules

Dual-wielding classes (`Marauder`, `Sentinel`, `Mercenary`, and `Gunslinger`) equip a second weapon in the Offhand slot and split weapon-based (`Melee` and `Ranged`) strikes into separate Mainhand (`MH`) and Offhand (`OH`) damage packets (`COMBAT-GAMEPLAY-BINARY-REFERENCE.md`).
Offhand weapon damage scales to roughly `30%` of equivalent mainhand weapon damage (`~70%` damage reduction penalty `[UNVERIFIED]` exact offhand weapon scalar across all ability types).
Offhand weapon attacks carry a base Accuracy penalty (`~66.67%` base or `-33%` offhand penalty on basic dual-wield attacks, or `~90%` base on certain special dual-wield hits `[UNVERIFIED]`), meaning offhand packets can miss or glance independently even when the character reaches `110%` Mainhand Accuracy.
Force and Tech abilities ignore offhand weapon accuracy penalties and resolve exclusively against Bonus Damage and Force/Tech Power.

### Ability Damage and Healing Formulas

Ability records store four formula parameters (`coeff` = `PARAM_COEFFICIENT` 136, `minShare` = `PARAM_STANDARD_HEALTH_MIN` 21, `maxShare` = `PARAM_STANDARD_HEALTH_MAX` 20, `amtMod` = `PARAM_AMOUNT_MODIFIER` 46) evaluated against `StandardHealth` looked up by attacker key and level in `cbtStandardDamageInfo` or `cbtStandardHealingInfo` (`REFERENCES.md`, `COMBAT-GAMEPLAY-BINARY-REFERENCE.md`).

```
Damage = coeff * BonusDamage + [minShare..maxShare] * StandardHealth + (1 + amtMod) * [WeaponMin..WeaponMax]
Healing = coeff * BonusHealing + [minShare..maxShare] * StandardHealth
```

For `effAction_Damage` (`91`) and `effAction_Heal` (`12`), no weapon damage term is added (`amtMod = -1.0` sentinel for non-weapon hits).
When `effAction_WeaponDamage` (`8`) executes without `WeaponMin`/`WeaponMax`, `amtMod` modifies the equipped weapon's rolled `[WeaponMin..WeaponMax]` range from `cbtWeaponPerLevelPrototype`.
Multi-tick DoTs and HoTs divide the total computed value evenly across ticks (`COMBAT-GAMEPLAY-BINARY-REFERENCE.md`).
Heals cannot miss, cannot be defended against, cannot be shielded, bypass Armor, and can score Critical Hits scaled by the caster's Critical Chance and Surge multiplier (`1.5 + SurgeBonus`).

### Alacrity, Global Cooldown, and Pacing

Alacrity increases character speed cleanly by dividing durations by `(1 + Alacrity / 100)` rather than subtracting a linear percentage (`COMBAT-GAMEPLAY-BINARY-REFERENCE.md`, `swtor_prep/src/combat.rs`).
The base `1.5`-second Global Cooldown (`BASE_GCD = 1,500` ms) rounds strictly upward to `0.1`-second boundaries (`[UNVERIFIED]` exact server tick quantization function).
Reaching a `1.4`-second GCD requires at least `7.15%` Alacrity (`2,054` rating without the Zeal guild perk, or `560` rating with Zeal), reaching a `1.3`-second GCD requires `15.38%` Alacrity (`5,431` rating without Zeal, or `3,209` with Zeal), and reaching a `1.2`-second GCD requires `25.0%` Alacrity.
Abilities marked with `ablIgnoreAlacrity` (`5,779` GOM objects) or effects marked `effIgnoreAlacrity` (`17,397` GOM objects) do not receive Alacrity speed-up (`COMBAT-GAMEPLAY-BINARY-REFERENCE.md`).

### Consumables, Stims, Adrenals, and Relics

Endgame characters combine persistent Stims, temporary Adrenals, in-combat Medpacs, and two Relic slots (`COMBAT-GAMEPLAY-BINARY-REFERENCE.md`, online 7.x guides).

| Item Category | Mechanics in SWTOR 7.x | Typical Stat Magnitude (`[UNVERIFIED]` exact 7.x rank table IDs) |
| --- | --- | --- |
| `Medpac` | Once-per-combat-encounter consumable heal (persists until combat reset) | Instant burst plus short HoT tick (`Advanced Kyrprax Medpac`) |
| `Stim` | `8`-hour persistent stat buff surviving death (1 active at a time) | `Proficient` (+Accuracy and Critical), `Versatile` (+Mastery and Power), or `Fortitude`/`Barrier` (+Endurance and Defense) |
| `Adrenal` | `15`-second burst cooldown (`3`-minute shared adrenal cooldown) | `Attack Adrenal` (+Power), `Triage Adrenal` (+Force/Tech/Heal or Mitigation), or `Shield`/`Absorb` Adrenals |
| `Relic` (Passive Proc) | Internal `20`-second ICD, `30%` proc chance on hit/heal, `6`-second duration | `Serendipitous Assault` (+Power proc), `Focused Retribution` (+Mastery proc), `Devastating Vengeance` (+Critical proc), `Reactive Warding` (absorb shield), `Shield Matrix`/`Imperiling Serenity` (+Shield/+Absorb) |
| `Relic` (On-Use Click) | Manual `2`-minute cooldown active buff | Temporary primary, power, crit, or shield burst |

### Level Scaling and NPC Rank Multipliers

When a character enters lower-level planets, Flashpoints, or Operations, Level Sync clamps `Mastery`, `Endurance`, `Power`, and weapon/armor health scaling to zone-specific ceilings while leaving tertiary ratings (`Accuracy`, `Critical`, `Alacrity`, `Shield`, and `Absorb`) un-capped at their character-level curve percentage (`COMBAT-GAMEPLAY-BINARY-REFERENCE.md`).
NPC enemies derive base health from `cbtStandardDamageInfo` scaled by `npcToughness` rank percentages measured in `swtor-dx12-emu` (`Weak 40%`, `Standard 100%`, `Strong 310%`, `Elite 600%`, `Champion 4,000%`, `Boss 4,000%`), with Story Mode solo Flashpoints scaling Champion and Boss HP to `25%` (`10x` standard HP).

## OpenHero Runtime Pipeline

Tracing OpenHero's live execution path from `.tor` GOM archives through `swtor_world`, `swtor_prep`, `sim`, `openhero`, and `flash_hud` reveals a split architecture.
Offline libraries and CLI helpers implement diminishing returns curves, item stat readers, and linear bonus damage math, whereas the live Bevy game loop leaves player offensive/defensive tertiary stats disconnected from equipped gear and runs combat resolution using `Stats::PLAYER` defaults plus a standalone armor sync pass.

### Archive Parsing and Stat Computation Layers

1. **GOM Table Decoding (`fmt_swtor` and `swtor_world`).** `Tables::read` (`crates/swtor_combat_data/src/combat.rs:221`) loads `cbtStandardDamageInfo` (`Tables::damage`), `cbtStandardHealingInfo` (`Tables::healing`), `cbtShieldPerLevel` (`Tables::shield`), `cbtStandardRatingInfo` (`Tables::rating`), `modDerivedStatMappingList` + `modDerivedStatModifiersList` (`Tables::derived`), `modStatData` (`Tables::names`), `cbtWeaponPerLevelPrototype` (`Tables::weapon`), and `cbtArmorPerLevel` (`Tables::armor`).
2. **Item Stat Extraction (`swtor_world`).** `combat::item_stats` (`crates/swtor_combat_data/src/combat.rs:82`) decodes `itmEquipModStats` `(stat_id, float)` pairs, and `read_loadout` (`combat.rs:126`) / `read_loadout_from_install` (`combat.rs:153`) sum them into `swtor_prep::stats::Ratings` via `Ratings::add_stat` (`crates/swtor_prep/src/stats.rs:662`).
3. **Curve and Sheet Evaluation (`swtor_prep` and `sim`).** `Curves::from_derived` (`crates/swtor_prep/src/stats.rs:543`) extracts `(cap, divisor)` pairs from `DerivedStats` for stat IDs `154` (accuracy), `156` (crit), `414` targeting `116 | 122` (crit from mastery), `255` (alacrity), `163` (defence), `128` (shield), `160` (absorb), and factor `5` (health per endurance), falling back to `Curves::level_50()` (`cap <= 62`) or `Curves::level_75()` (`cap > 62`). `swtor_prep::stats::sheet` (`stats.rs:713`) computes `Sheet`, and `sim::resolve::stats_from_sheet` (`crates/sim/src/resolve.rs:225`) converts `Sheet` into `sim::resolve::Stats` while hardcoding `resist: 0` and `glance: 0`.
4. **Disconnection from Live Runtime (`openhero`).** Workspace-wide inspection confirms that neither `crates/openhero/` nor `crates/sim/` (outside unit tests in `crates/sim/src/tests.rs:694` and `crates/sim/src/resolve.rs:584`) ever calls `Curves::from_derived`, `swtor_prep::stats::sheet`, `sim::resolve::stats_from_sheet`, or `swtor_world::combat::read_loadout`. Only `crates/cli/src/main.rs` invokes those functions offline to inspect `data/combat/loadout.txt`.

### Live Player Initialization and Gear Synchronization

```
PlayerInventory (equipped items)
   |-- total_armor_rating() ---> panels_sync.rs:1319 ---> armory::sync_player_armor() ---> Unit.stats.armour (ONLY)
   |-- weapon / item mods -----> (DISCONNECTED from Unit.stats, Unit.pace, and kit ability damage)

armory::arm_player (armory.rs:3624)
   |-- player_kit(..., bonus_damage: 0.0, synthetic player_weapon) ---> AbilityDef.damage baked once
   |-- player_health(...) * 100 -------------------------------------> Unit.max_hp
   |-- Unit::new ----------------------------------------------------> Unit.stats = Stats::PLAYER, Unit.pace = 100
```

When a player enters an area or levels up (`crates/viewer_combat/src/armory.rs:3624` and `3746`), `arm_player` builds the class `Kit` via `armory.player_kit(install, class, discipline, level)`.
Inside `swtor_world::arsenal::player_kit` (`crates/swtor_combat_data/src/arsenal.rs:571`), `Caster` hardcodes `bonus_damage: 0.0` (`arsenal.rs:600`) and substitutes a synthetic weapon from `arsenal::player_weapon` (`arsenal.rs:253`) using `PLAYER_WEAPON_QUALITY = 3` at player level instead of reading the weapon equipped in `PlayerInventory`.
`Unit::new` (`crates/sim/src/lib.rs:579`) initializes `stats: Stats::PLAYER` (`accuracy: 1000`, `defence: 50`, `resist: 0`, `crit: 50`, `surge: 500`, `shield: 0`, `absorb: 0`, `armour: 0`, `glance: 0`, `bonus_damage: 0`, `bonus_healing: 0`) and `pace: 100` (`0%` alacrity).
`arm_player` sets `me.max_hp = swtor_world::arsenal::player_health(...) * 100` (`armory.rs:3676`), which linearly interpolates standard table shares rather than reading Endurance, and updates `me.stats.armour` via `sync_player_armor` (`armory.rs:3732`).
On every frame in `crates/openhero/src/flash/panels_sync.rs:1318`, `inventory.total_armor_rating()` feeds `crate::armory::sync_player_armor(&mut game, total_armor, level as u8)` (`armory.rs:3611`), which writes ONLY `me.stats.armour` via `sim::resolve::armour_reduction(total_armor_rating, level)`.
Equipped gear in `PlayerInventory` never updates `me.stats.bonus_damage`, `me.stats.bonus_healing`, `me.stats.crit`, `me.stats.surge`, `me.stats.accuracy`, `me.stats.defence`, `me.stats.shield`, `me.stats.absorb`, `me.max_hp`, or `me.pace`.

### Live Ability Damage, Healing, and Resolution Execution

1. **Ability Definition Build Time (`swtor_world/src/combat.rs`).** `combat::definition` (`combat.rs:738`) maps `SpellType::Force` and `SpellType::Tech` to `Attack::Force` and `Attack::Tech`, and maps `SpellType::None` with `range > MELEE_REACH` to `Attack::Ranged` (`<= MELEE_REACH` to `Attack::Melee`). It never reads `DamageType`, leaving every ability at `DamageType::Kinetic` (`combat.rs:735`). Direct damage evaluates `worked_with` once at kit-build time (`combat.rs:850`) and bakes `(hit.min + hit.max) / 2` into `AbilityDef.damage` (`combat.rs:859`). Direct heals store `sim::Heal { coefficient, standard_health, share }` (`combat.rs:938`) for runtime resolution. Follow-up strikes explicitly skip `PARAM_WEAPON_SLOT == 2` offhand actions (`crates/fmt_swtor/src/gom/known.rs:584`).
2. **Sim Cast and Cooldown Pacing (`crates/sim/src/lib.rs`).** `use_ability` applies `u.pace` to cast start (`lib.rs:2080`), GCD via `swtor_prep::combat::gcd_at_pace(pace)` (`lib.rs:2093`), and cooldowns/charges via `swtor_prep::combat::paced` (`lib.rs:2102`, `2109`), without checking `ablIgnoreAlacrity` or `effIgnoreAlacrity`.
3. **Hit Resolution (`crates/sim/src/resolve.rs` and `crates/sim/src/lib.rs`).** `land_inner` (`crates/sim/src/lib.rs:2865`) builds `Strike` from `u.damage_of(def)` (plus `Aura` damage meta-stats), gathers `effective_stats` (`crates/sim/src/aura.rs:1125`) including `Guard::defence` and `+200` `COVER_RANGED_DEFENCE`, and calls `sim::resolve::resolve` (`crates/sim/src/resolve.rs:323`). `resolve` runs four separate RNG checks. First, Roll 1 avoids an attack if `!s.periodic && rng.chance((avoid - over).max(0))` where `avoid` equals `target.defence` for `Melee` and `Ranged` or `target.resist` for `Force` and `Tech`, and `over` equals `(attacker.accuracy - 1000).max(0)`. Second, weapon attacks roll Glance when `s.attack.is_weapon() && !s.periodic && rng.chance(target.glance)`, cutting `GLANCE_CUT = 300` and blocking Critical hits. Third, attacks roll Critical when `!glanced && s.can_crit && rng.chance(attacker.crit)`. Fourth, non-critical hits roll Shield when `!critical && target.shield > 0 && rng.chance(target.shield)` without checking `DamageType`, and finally Armor reduces damage when `s.damage_type.armour_applies()`. `land_inner` then multiplies `aura_scaled_damage`, `Guard` cuts, `BLOCKED_PERCENT`, `deflect`, and `soak` absorb shields (`lib.rs:2932–2951`).
4. **Heal Resolution (`crates/sim/src/resolve.rs`).** `sim::resolve::heal` (`resolve.rs:248`) calls `ability_healing` dynamically using the live `Unit.stats.bonus_healing`, rolls inside `share`, and independently crits at `stats.crit` multiplying by `(1000 + stats.surge) / 1000`.
5. **UI Stat Presentation (`openhero/src/flash` and `flash_hud`).** `panels_sync.rs:1357` passes `char_stats::Inputs::from_unit(me, level)` (`crates/openhero/src/flash/char_stats.rs:61`), which translates `me.stats` and `total_armor` into Scaleform `DAMAGE`, `SURVIVABILITY`, `SUPPORT`, and `as.VariablesPlayer` details, while leaving `Inputs.alacrity = 0.0` (ignoring `me.pace`), omitting `defenseShieldChance`, and hardcoding all `attribute*` fields (`Mastery`, `Endurance`, `Power`, `Charisma`, `Accuracy`, `CriticalChance`, `Alacrity`, `Defense`, `Shield`, `Absorb`) plus `defenseAbsorbRating` and `defenseGlanceChanceRating` to `0.0` (`char_stats.rs:175–190`). Separately, the optional `bevy_char_sheet.rs:324–325` computes placeholder UI numbers `damage_stat = 80 + item_rating * 2` and `support_stat = 40 + item_rating`. In tooltips (`crates/flash_hud/src/ext/gets_item.rs:90–103`), `item_stats` hardcodes item `Shield Chance` and `Shield Absorption` to `0`, and `getsItemDescription` (`gets_item.rs:180`) describes every consumable as `"Restores 35% of maximum health on use."` matching `UseItemOutcome::ConsumedHeal { heal_percent: 35 }` (`inventory_ui.rs:54`).

## Parity Inventory

1. **Diminishing returns formula shape.** `swtor_prep::stats::diminishing` (`crates/swtor_prep/src/stats.rs:200`) and `fmt_swtor::gom::known::DerivedStats::value` (`crates/fmt_swtor/src/gom/known.rs:1707`) both implement SWTOR's exact exponential asymptotic formula `cap * (1 - (1 - 0.01 / cap)^(rating / (level * divisor)))`.
2. **Linear bonus damage and healing coefficients.** `swtor_prep::stats` (`crates/swtor_prep/src/stats.rs:615–618`) implements SWTOR's exact 7.x coefficients (`DAMAGE_PER_MASTERY = 0.2`, `DAMAGE_PER_POWER = 0.23`, `HEALING_PER_MASTERY = 0.14`, `HEALING_PER_POWER = 0.17`) covering Mastery, Power, Force Power, and Tech Power (`Ratings::add_stat` lines `666–668`).
3. **Alacrity speed division and GCD step rounding.** `swtor_prep::combat::paced_by` (`crates/swtor_prep/src/combat.rs:1189`) and `gcd_with_alacrity` (`combat.rs:1209`) divide time by `(100 + alacrity_percent)` and round `BASE_GCD = 1,500` ms up to `100` ms tiers, matching SWTOR's published `7.143%` (`1.4` s), `15.385%` (`1.3` s), and `25.0%` (`1.2` s) thresholds (`combat.rs:1284–1309`).
4. **Standard damage and healing ability formula structure.** `sim::resolve::ability_damage` (`crates/sim/src/resolve.rs:150`) and `ability_healing` (`resolve.rs:210`) implement `coeff * bonus + share * standard_health + (1 + amt_mod) * weapon`, treating `amount_modifier <= -1.0` as non-weapon abilities.
5. **Base character percentages.** `swtor_prep::stats` (`crates/swtor_prep/src/stats.rs:707–710`) and `sim::resolve::Stats::PLAYER` (`crates/sim/src/resolve.rs:87–99`) match SWTOR's ungeared baselines (`100%` special accuracy, `5%` defense, `5%` critical chance, `+50%` surge, `0%` shield, `0%` absorb).
6. **Excess accuracy cancellation against avoidance.** `sim::resolve::resolve` (`crates/sim/src/resolve.rs:326–331`) subtracts `(attacker.accuracy - 1000).max(0)` from target defense (for weapon attacks) or target resist (for Force and Tech attacks), matching SWTOR's `110%` accuracy cancellation against boss defense.
7. **Critical strike versus Shield exclusion and Absorb reduction.** `sim::resolve::resolve` (`crates/sim/src/resolve.rs:347–353`) adds `attacker.surge` on crits, skips shield checks when `critical == true`, and subtracts `target.absorb` share when `shielded == true`.
8. **Armor applies exclusively to Kinetic and Energy damage.** `DamageType::armour_applies` (`crates/sim/src/resolve.rs:53`) returns `true` for `Kinetic` and `Energy` and `false` for `Internal` and `Elemental`.
9. **Healing criticals and immunity to avoidance/armor/shield.** `sim::resolve::heal` (`crates/sim/src/resolve.rs:248`) skips hit, shield, and armor checks and scales critical heals by `(1000 + stats.surge) / 1000`.
10. **Archive table readers for weapons, armor, shields, and derived curves.** `fmt_swtor::gom::known` (`crates/fmt_swtor/src/gom/known.rs:989–1740`) decodes `cbtStandardDamageInfo`, `cbtStandardHealingInfo`, `cbtShieldPerLevel` (`5%` base chance, `15%`/`18%`/`20%` base absorb), `cbtWeaponPerLevelPrototype`, `cbtWeaponPrototype`, `cbtArmorPerLevel`, `cbtStandardRatingInfo`, `modStatData`, `modDerivedStatMappingList`, and `modDerivedStatModifiersList`.
11. **Multi-tick periodic division with remainder handling.** `swtor_prep::combat::per_tick` and `spread` (`crates/swtor_prep/src/combat.rs:1234–1260`) split total DoT/HoT values across ticks and assign integer truncation remainders to the final tick.
12. **Level 75 endurance conversion and curve baseline constants.** `Curves::level_75()` (`crates/swtor_prep/src/stats.rs:515–532`) matches verified level 75 Endurance (`14.0` HP/point above `39,695.0` base = `52,295` HP at `900` Endurance), `armour_constant = 26,975.0`, and published level 75 tertiary curve divisors.
13. **NPC rank HP multipliers and Story Mode flashpoint scaling.** `swtor_world::arsenal::Practice` (`crates/swtor_combat_data/src/arsenal.rs:57`) implements `swtor-dx12-emu` rank ratios (`[40, 100, 310, 600, 4_000, 4_000]`%), and `story_mode_hp_scale` (`arsenal.rs:956`) scales Champion and Boss HP (`toughness >= 6`) to `25%` (`10x` standard) inside Story Mode flashpoints.
14. **Cover ranged defense and threat rules defaults.** `sim::World::land_inner` adds `COVER_RANGED_DEFENCE` (`+200` per mille) to ranged defense while in cover (`crates/sim/src/lib.rs:2902`), and `ThreatRules::default()` (`crates/swtor_prep/src/combat.rs:410`) defines `100%` damage threat, `50%` split heal threat, `110%` aggro switch, and `75%` guard threat share.

## Divergence Inventory

| Area | SWTOR Reference Behavior | OpenHero Implementation | Exact Rust Location | Impact |
| --- | --- | --- | --- | --- |
| Live gear to combat stats pipeline | Equipped gear `itmEquipModStats`, primary stats, and `DerivedStats` drive Bonus Damage, Bonus Healing, Crit, Accuracy, Alacrity, Defense, Shield, Absorb, and Max HP | `PlayerInventory` gear stats never reach `Unit.stats` or `Unit.pace`. `arm_player` passes `bonus_damage: 0.0`, `Unit::new` keeps `Stats::PLAYER` and `pace: 100`, and only `sync_player_armor` writes `Unit.stats.armour`. | `crates/viewer_combat/src/armory.rs:3611–3733`, `crates/openhero/src/flash/panels_sync.rs:1318`, `crates/swtor_combat_data/src/arsenal.rs:600`, `crates/sim/src/lib.rs:579` | Equipped mods, Mastery, Power, Accuracy, Crit, Alacrity, Shield, and Absorb have zero effect in live combat |
| Equipped weapon damage lookup | Mainhand and offhand ability weapon terms read equipped weapon item damage range | `player_kit` ignores `PlayerInventory` mainhand and constructs a synthetic weapon from `arsenal::player_weapon` (`PLAYER_WEAPON_QUALITY = 3` at player level) | `crates/swtor_combat_data/src/arsenal.rs:253–274`, `601` | Equipping higher or lower rating weapons in the UI does not alter combat ability damage |
| Armor reduction formula in runtime | Level 75+ uses updated armor curve (`26,975` at 75, and `55 * Level + Constant` `[UNVERIFIED]` at 80) instead of level 50 constants | `armory::sync_player_armor`, `panels_sync.rs`, and `arsenal::npc_fight` all call `sim::resolve::armour_reduction`, which hardcodes `rating / (rating + 240 * level + 800)` even at level 75/80 | `crates/sim/src/resolve.rs:132–137`, `crates/viewer_combat/src/armory.rs:3615`, `crates/swtor_combat_data/src/arsenal.rs:1099` | Level 75/80 armor damage reduction is computed against the obsolete level 50 formula instead of `Curves::level_75().armour_constant` |
| Ability `DamageType` parsing | Every ability carries explicit `Kinetic`, `Energy`, `Internal`, or `Elemental` damage type | `combat::definition` never sets `def.damage_type`, leaving every GOM ability at `DamageType::Kinetic` | `crates/swtor_combat_data/src/combat.rs:734–843` | Bleeds, poisons, and internal Force/Tech strikes are incorrectly reduced by target Armor |
| Shield applicability by damage type | Since Patch 2.0, Shield applies only to `Kinetic` and `Energy` attacks (all AttackTypes) and never to `Internal` or `Elemental` | `sim::resolve::resolve` rolls `target.shield` on every non-critical hit without checking `s.damage_type.armour_applies()` | `crates/sim/src/resolve.rs:350` | Synthetic `Internal` and `Elemental` abilities in `sim` can be shielded |
| Roll 2 probability distribution (`Crit` vs `Shield`) | Standard PvE evaluates Crit and Shield on a unified `[0, 100%]` roll so Shield loses chance only when `Crit% + Shield% > 100%` | `resolve::resolve` performs two independent `rng.chance` calls (`rng.chance(attacker.crit)` followed by `!critical && rng.chance(target.shield)`) | `crates/sim/src/resolve.rs:342`, `350` | Effective Shield rate becomes `(1 - Crit) * Shield` instead of raw `Shield`, silently nerfing shields even below `100%` sum |
| Surge / Critical Multiplier scaling | Since Patch 4.0, Critical Rating (`stat 156`) feeds both Critical Chance and Critical Multiplier (`Surge`) above `50%` | `Curves::from_derived` maps `stat 156` only to `crit`. `Ratings::add_stat` never writes `ratings.surge`, so `stats::sheet` leaves `surge_percent` stuck at `50.0`. | `crates/swtor_prep/src/stats.rs:582`, `669`, `725` | Gear Critical Rating never increases Critical Multiplier above `+50%` |
| Dual-wield and offhand attacks | Dual-wield abilities emit secondary offhand hits (`~30%` damage, `~66.67%` or `~90%` base accuracy `[UNVERIFIED]`) | `fmt_swtor::gom::known::follow_up_actions` explicitly skips `PARAM_WEAPON_SLOT == 2`, and `Weapon::spec` reads mainhand only | `crates/fmt_swtor/src/gom/known.rs:584–586`, `crates/swtor_combat_data/src/arsenal.rs:280–289` | Offhand weapon strikes, offhand misses, and offhand stats are absent from simulation |
| Player health derivation | `MaxHP = BaseHealth + Endurance * HealthPerEndurance` (modified by tank passives and Level Sync) | `arsenal::player_health` interpolates a linear multiplier (`4.0x` at level `<= 50` toward `52,295 / standard(75)` at `75`) from `cbtStandardDamageInfo` | `crates/swtor_combat_data/src/arsenal.rs:903–922`, `crates/viewer_combat/src/armory.rs:3676–3681` | Player health ignores Endurance on gear and uses an enemy-table curve |
| Static baked ability damage vs dynamic healing | Ability damage and healing both react immediately to temporary Power/Mastery/Bonus Damage procs | `combat::definition` bakes `BonusDamage` into `AbilityDef.damage` at load time, while `sim::resolve::heal` evaluates `stats.bonus_healing` dynamically on cast | `crates/swtor_combat_data/src/combat.rs:850–859`, `crates/sim/src/resolve.rs:257–262` | Buffing `Unit.stats.bonus_damage` in combat does not scale registered damage abilities |
| Consumables and Medpacs | Distinct Medpacs, 8-hour Stims, 15s Adrenals, and Relic procs | `inventory_ui.rs` and `gets_item.rs` treat every consumable as a `35%` max-HP Medpac (`heal_percent: 35`) | `crates/openhero/src/flash/inventory_ui.rs:52–55`, `crates/flash_hud/src/ext/gets_item.rs:180` | All consumables behave identically as `35%` heals. Stims, Adrenals, and Relics have no effect. |
| Item tooltip shield stats and offhand seed icon | Items display actual Shield Chance and Shield Absorption, and the starter offhand uses an offhand generator, focus, or weapon | `gets_item::item_stats` hardcodes item `Shield Chance` and `Shield Absorption` to `0`. `resolve_gear_icons` resolves the starter `offhand` icon using a DPS Relic FQN. | `crates/flash_hud/src/ext/gets_item.rs:93`, `101–102`, `crates/openhero/src/flash/inventory_ui.rs:643–645` | Offhand shields display `0%` in tooltips and starter offhand icon borrows a relic icon |
| Character Sheet `Inputs` and `bevy_char_sheet` fallback | Sheet reads live Alacrity, Shield Chance, Primary Attributes, and computed combat blocks | `Inputs::from_unit` leaves `alacrity: 0.0` (ignoring `u.pace`). `detail_fields` hardcodes all `attribute*`, `defenseAbsorbRating`, and `defenseGlanceChanceRating` fields to `0.0` and omits `defenseShieldChance`. `bevy_char_sheet` shows `80 + item_rating * 2`. | `crates/openhero/src/flash/char_stats.rs:61–78`, `175–191`, `crates/openhero/src/flash/bevy_char_sheet.rs:324–325` | UI details show `0` attributes and `0%` alacrity, and Bevy sheet fallback uses synthetic item-rating formulas |
| NPC defense, resist, armor, and static stats | NPC defense, resist, armor, and crit scale with NPC type and level while `cbtShieldPerLevel` holds shield tiers | `armory.rs` copies `tables.shield.first()` `melee_chance` and `force_chance` (`5%`) into `unit.stats.defence` and `unit.stats.resist`, leaving `crit: 50`, `surge: 500`, `accuracy: 1000`, and `shield: 0` static. `arm_area_enemies` (`3135`) and `arm_foes` (`3810`) assign `unit.stats.armour = spec.fight.armour` (or `fight.armour`) from `NPC_ARMOUR_WEIGHT` (`Medium`, quality `3`), whereas `spawn_enemy` (`2867–2886`) never assigns armor and leaves `unit.stats.armour` at `0` from `Unit::new`. | `crates/viewer_combat/src/armory.rs:2867–2886`, `3131–3136`, `3810`, `crates/sim/src/resolve.rs:108–120`, `crates/sim/src/tuning.rs:15–19` | Bosses lack `10%` PvE defense, shielded NPCs never shield, area/armory enemies share medium armor, and dynamically spawned enemies have `0` armor |
| Basic weapon accuracy and `level_floor` clamping | Basic attacks (`abl.flurry.*`) start at `90%` Accuracy (`[UNVERIFIED]`), while `DerivedStats::value` divides by `level.max(1)` | `Stats::PLAYER` uses `1000` (`100%`) accuracy for all abilities. `stats::diminishing` clamps `level` at `level_floor = 20` while `DerivedStats::value` does not. | `crates/sim/src/resolve.rs:88`, `crates/swtor_prep/src/stats.rs:200–205`, `609`, `crates/fmt_swtor/src/gom/known.rs:1706–1708` | Basic attacks do not miss against `5%` defense targets, and low-level rating math differs between `swtor_prep` and `fmt_swtor` |
| Glance combat mechanic | No general `30%` flat `GLANCE_CUT` stat exists on standard players or NPCs. Glancing applies to specific dual-wield offhand misses or legacy mechanics. | `sim::resolve::resolve` implements `target.glance` cutting `tuning::GLANCE_CUT = 300` (`30%`) and preventing Crits on weapon attacks (`[estimate]` in `tuning.rs`) | `crates/sim/src/resolve.rs:75–77`, `341–345`, `crates/sim/src/tuning.rs:25–27` | Non-standard glance branch exists in `resolve` while remaining `0` on all active units |
| Tank stance threat multiplier | Tank stances multiply threat by `~2:1` (`[UNVERIFIED]`) | `ThreatRules::default().tank_stance` sets `250` (`2.5x`) threat multiplier | `crates/swtor_prep/src/combat.rs:414` | Tank threat generation scales `25%` higher than the `2.0x` community baseline |

## Missing Features Inventory

1. **Runtime Stat Pipeline Bridge.** No system aggregates `PlayerInventory` item records (`itmEquipModStats`, weapon min/max, shield spec, armor weight, class buffs, and discipline passives) through `Curves::from_derived` and `stats::sheet` into `Unit::stats`, `Unit::pace`, `Unit::max_hp`, and dynamic ability damage.
2. **Item Modification Slot Assembly.** Modular gear shells (`Armoring`, `Mod`, `Enhancement`, `Color Crystal`, `Hilt`, `Barrel`, and `Augment`) are not decoded from `itm.*` sub-slot references into effective item stats.
3. **Alacrity Exclusion Flags.** `swtor_world::abilities` and `swtor_world::combat` do not parse `ablIgnoreAlacrity` (`0x4000_0027_a21e_57ff`) or `effIgnoreAlacrity` (`0x4000_0027_a21f_1b4e`, `docs/census/fields-by-kind.txt:39`), so `sim` scales all cooldowns and casts uniformly whenever `pace > 100`.
4. **Offhand Damage and Accuracy Handling.** No code evaluates offhand weapon damage scalars, offhand accuracy penalties, or dual-wield (`PARAM_WEAPON_SLOT == 2`) sub-actions in `swtor_world::combat` or `sim::resolve`.
5. **Consumable Categories Beyond Medpacs.** Stims (8-hour persistent stat buffs), Adrenals (15-second burst stat buffs with shared combat lockout), and Combat Medpac once-per-fight lockouts are unimplemented.
6. **Proc and Click Relics.** Neither internal-cooldown proc triggers (`Serendipitous Assault`, `Focused Retribution`, `Devastating Vengeance`) nor on-use click Relic buffs exist in `sim` or `openhero`.
7. **Tactical Items and Legendary Implants.** Level 75–80 tactical slot (`EQUIP_SLOT_TACTICAL`, slot `15` in `getsPlayerEquipmentSlotInfo`) and Legendary Implant set-bonus passive effects are not read or evaluated in combat.
8. **Level Sync and Planetary Stat Caps.** Done for areas: `swtor_combat_data::level_sync` holds a player over the area's `sysAreaLevelSync` level to that level. The bolster and the limit of a flashpoint's story mode are applied too.
9. **Account Legacy and Companion Stat Bonuses.** Companion story unlock bonuses (`+1%` Accuracy, `+1%` Crit, `+1%` Surge, `+1%` Max HP, `+1%` Healing Received) and `Presence`-scaled companion combat stats are unimplemented (companions are not spawned in `sim`).
10. **Mid-Cap Level Interpolation (`51..79`).** `Curves::for_cap` (`crates/swtor_prep/src/stats.rs:598`) hard-switches at level `62` between `level_50()` and `level_75()` instead of interpolating multi-cap derived curve rows across levels `51..79` when `DerivedStats` is absent.
11. **Shield and Glance Rating Detail Plumbing.** `char_stats::detail_fields` (`crates/openhero/src/flash/char_stats.rs:170`) omits `defenseShieldChance`, hardcodes `defenseAbsorbRating` and `defenseGlanceChanceRating` to `0.0`, and omits primary/secondary attribute totals (`Mastery`, `Endurance`, `Power`, `Presence`).
12. **Equipment Shield Generator Detection.** Equipped offhands do not inspect `itmShieldSpec` (`known::ITM_SHIELD_SPEC`) to grant base `cbtShieldPerLevel` shield chance and absorb when a Shield Generator is equipped versus a Focus or Generator.
13. **Dynamic Weapon Damage in `sim::AbilityDef`.** `sim::AbilityDef` stores a single midpoint `damage: Centi` (`crates/swtor_combat_data/src/combat.rs:859`) instead of storing `(coefficient, share, amount_modifier, min_share, max_share, weapon_min, weapon_max)` so `sim::resolve` can roll weapon variance and apply live `Unit::stats.bonus_damage` at hit time.
14. **Damage Type Mitigation Breakdown and `Resist` / `Glance` Base Distinction.** `swtor_world::combat` lacks `effAction` damage-type decoding (`Kinetic`, `Energy`, `Internal`, `Elemental`), and `sim` lacks per-class/per-discipline passive `DamageReduction` (`stat 21..24`) aggregation from talent packages.
15. **Guild Perks (`Zeal`) and Class Buffs.** Class buff stat effects (`+5%` Mastery, `+5%` Endurance, `+5%` Critical Chance, `+10%` Internal/Elemental Damage Reduction, `+5%` Bonus Damage/Healing) and guild alacrity perks are absent from runtime stat calculation.

## Open Uncertainties

1. **Authoritative Level 80 Diminishing Returns Divisors `[VERIFIED - Phase 1 GOM]`.** Live GOM `modDerivedStatModifiersList` rows confirm all level 80 `(C, D)` diminishing-returns parameters (`Accuracy` `0.30/3.2`, `Critical` chance `0.30/2.41`, `Critical` surge `0.30/2.41`, `Defense` `0.30/5.0`, `Shield` `0.50/2.079`, `Absorb` `0.50/2.189`, `Alacrity` `0.30/3.2`, `Mastery Crit` `0.20/12.93`, and `Endurance` `14` health per point at levels `71..85`).
2. **Authoritative Level 80 Armor Constant and `cbtArmorPerLevel` Mapping `[VERIFIED - Phase 1 GOM]`.** `dcvCombatSystemsPerLevelPrototype` defines armor damage reduction as `clamp(R / (R + mult[L] * L + 800), 0, 0.75)` using defender level `L`, where `mult[L]` is `200` for levels `1..50`, `349` at level `75`, and `389.99` for levels `80..85`.
3. **Exact `cbtStandardDamageInfo` and `cbtStandardHealingInfo` Key Assignment `[VERIFIED - Phase 1 GOM]`.** Both tables index by the `npcToughness` enum (`2` weak, `3` standard, `4` strong, `5` boss_1, `6` boss_raid, `7` player, `8` companion, and `9..11` boss_2..4), so players use key `7` rather than `10`.
4. **Exact Roll 2 PvP vs PvE Crit-Shield Server Resolution Order `[UNVERIFIED - Server]`.** While PvE treats Roll 2 as mutually exclusive with Crit preventing Shield, exact 7.x server handling in PvP (following Patch 5.9.2 crit-versus-shield changes) and whether PvE boss attacks ever roll `> 0%` Crit remain unverified on the live server.
5. **Dual-Wield Offhand Accuracy and Damage Coefficients Across Ability Types `[VERIFIED - Phase 1 GOM]`.** `cbtWeaponPrototype` sets `stat 126 = -0.22` (`-22%` accuracy) and `stat 127 = -0.75` (`25%` offhand damage) on `wpn.pc.lightsaber`, `wpn.pc.pistol`, `wpn.pc.vibroblade`, `wpn.pc.vibroblade_tech`, and `wpn.pc.trainingsaber`, and `0.0` on all other weapon specs.
6. **Basic Weapon Attack `90%` vs `100%` Base Accuracy `[VERIFIED - Phase 1 GOM]`.** `cbtWeaponPrototype` sets `stat 11 = 1.0` (`100%` base accuracy) on every `wpn.pc.*` spec, and no `90%` basic-attack accuracy penalty exists in GOM data.
7. **Exact Player Base Health Curve and Class/Discipline Endurance Multipliers `[UNVERIFIED - Archive + Server]`.** Exact server base health values at levels `1..80` (excluding `39,695` measured at level 75) and per-discipline tank Endurance bonuses (`+3%`–`+5%`) require further archive and server verification.
8. **Exact Level Sync Planet and Instance Stat Caps `[UNVERIFIED - Server]`.** Each area's level limit is in the client (`sysAreaLevelSync`). How much of each stat is left on gear better than premium is not, and needs live server captures.
9. **Exact GCD Quantization and `alacrity` Rounding Behavior `[UNVERIFIED - Server]`.** Whether the retail server strictly rounds `1.5 / (1 + alacrity)` up to `0.1`-second steps or aligns actions to a discrete server tick cadence remains unverified without live packet captures.
10. **Exact Tank Stance Threat Multiplier `[VERIFIED - Phase 1 GOM]`.** All six tank stances add `+2.0` to `stat 81` (`3.0x` threat, matching their `+200%` tooltip text), alongside `dcvThreatHealingMod = 0.5`, `dcvAITargetSwitchMeleeThreshold = 1.1`, and `dcvAITargetSwitchRangedThreshold = 1.3`.
11. **Exact NPC Base Stats (`Crit`, `Accuracy`, `Defense`, `Resist`, `Armor`) `[UNVERIFIED - Server]`.** Client `npc.*` records do not carry full combat stat blocks, so exact NPC base critical chance (`0%` in Operations vs `5%`), PvE boss `10%` defense and resist, and rank-dependent armor weights remain server-only.
12. **Exact NPC Weapon Damage Share (`NPC_WEAPON_SHARE`) `[UNVERIFIED - Server]`.** `crates/swtor_combat_data/src/combat.rs:503` sets `NPC_WEAPON_SHARE = 0.1` as an estimate because `swtor-dx12-emu`'s level-1 `0.4` capture produces oversized hits at level 75, and exact server weapon scaling for NPCs remains unverified.
