# OpenHero Ground Combat Parity Plan

> The progress section is a record, not the current state. Its newest entry is at the top, and the counts for 22 December 2026 match `plan.json`. The sections from "This section was last updated on 2026-12-21" down are older. Source paths in `plan.json` were updated after the crates were split. Current docs: [Status](../STATUS.md) and [How combat and movement work](../GAMEPLAY.md).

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

## Progress

`docs/HANDOFF-COMBAT-PARITY.md` records what the latest session did, the rules it inferred, and what to pick up next.

A completion sprint on 2026-12-22 (`feat/combat-parity-finish`, 14 commits `c1fa121..efd3e1a`) resolved the remaining 19 non-SSD2 findings across Phase 1, Phase 2, and Phase 3 and marked `WP-2.7`, `WP-3.1`, and `WP-3.4` as `implemented`:

- Phase 1 stats, gear, and character sheet (`c1fa121`, `0f93119`, `ade6010`, `720ba8f`, `60baa02`, `efd3e1a`): resolved `SM-D13`, `SM-M02`, `SM-M08`, `SM-M09`, `SM-M10`, `SM-D02`, `SM-D12`, `SM-D14`, `SM-M14`, and `SM-M15`, plus Soresu Form / Ion Cell / Ion Gas Cylinder armor rating scaling before diminishing returns.
- Phase 2 auras, conditions, telegraphs, crowd control, and natural cover (`68145a7`, `6beb1b3`, `6e720bf`, `ab8df9e`, `f5ae650`): resolved `AE-D04`, `SM-M03`, `AC-M06`, `AC-D02`, `AE-M09`, `AC-M04`, and `AE-M06`.
- Phase 3 Sprint aura and `ClassRoster` cleanup (`8b0629a`, `71837a2`, `cca91a1`): resolved `AC-D14` and `CR-D11`.

`plan.json` now lists `WP-4.5` as `in_progress`, so 34 packages are `implemented`. The counts below are from 22 December.

As of 2026-12-22, 35 of the 40 work packages are `implemented` and 5 (`WP-6.1` through `WP-6.5`) are `blocked_ssd2`. Of the 229 in-scope findings, 191 are `resolved`, 1 is `in_progress` (`AE-U02`), and 37 are `blocked_ssd2`. All unit test suites (`input` 34/34, `fmt_swtor` 352/352 with 1 ignored, `swtor_prep` 74/74, `sim --lib` 246/246, `swtor_combat_data --lib` 119/119 with 3 ignored, `swtor_world --lib` 328/328 with 2 ignored, `flash_hud` 59/59 with 7 ignored, and `openhero` `flash::discipline` + `flash::char_stats` 13/13) and `scripts/viewer-quick.sh` passed.

A Phase 5 sprint on 2026-12-21 implemented `WP-5.1` through `WP-5.7` on branch `combat-p5/combined` and resolved all 31 Phase 5 findings:

- `WP-5.1` fixed `ENERGY_STYLE_*` codes (`1..=9`), `ENERGY_REGEN_*` (`1..=5`), and `TMRTIMERTYPE_*` (`1..=3`) constants, added per-unit resource styles and Cells scaling, wired four-tier resource regen telemetry, surfaced secondary class stack pools as buff tray trackers, added charge stack and recharge timer fields, and replaced generic NPC class labels with toughness, vendor, and trainer labels (`CR-D02`, `CR-M03`, `UI-D01`, `UI-D08`, `UI-M08`, `UI-M09`).
- `WP-5.2` wired live `timerID`, `timerChargeID`, and `isAutoCastOn` in `GetsAbility`, fed alacrity-scaled GCD, cooldowns, charges, `minRange`, `isModal`, `isInUse`, line-of-sight and arc usability, and dynamic proc glows to quickslots, and emitted full player and target Resolve telemetry (`AE-M11`, `AC-D13`, `UI-D02`, `UI-D03`, `UI-D13`).
- `WP-5.3` wired the Focus Target unit frame and castbar, Party and Operations group composition and member frames, target castbar pushback updates via `updateCharacterCastTime`, and center-screen red `systemMessage` refusal banners with error audio cues (`UI-D05`, `UI-M01`, `UI-M03`, `UI-M06`, `UI-M07`).
- `WP-5.4` added per-category Flytext filtering, lane anchoring, and outline scaling, formatted timestamped six-digit hex combat log chat messages for tab 2, enforced Death Window return timers, Medical Probe charge limits, restricted-zone lockouts, and escalating field-revive timers, added Outfitter weapon-class compatibility checks, and wired hover glow kinds, focus and cast-telegraph target rings, and range-aware ground AoE cursors (`UI-D04`, `UI-D06`, `UI-D07`, `UI-D12`, `UI-M04`, `UI-M10`).
- `WP-5.5` connected `physics::ragdoll` (`SWTOR_PLAN` for humanoids with `Template::auto` fallback) to defeated actors in `swtor_world::driver` and `viewer_bodies::driven`, with muscle relaxation schedules, local ground patches, clamped fatal impulses, Bevy Y-up to ragdoll Z-up basis conversion, and revive cleanup (`UI-D10`, `UI-M11`).
- `WP-5.6` added runtime `.mph` blend-tree evaluation across `Value`, `Blend2`, `Switch`, `StateMachine`, and `Additive` hit-flinch nodes with `speed_scale` extraction, and wired combat head look-at, ranged torso aim-pitch, slope foot grounding IK, and procedural combat facial expressions (`UI-D09`, `UI-M12`, `UI-M13`).
- `WP-5.7` wired `encounter_music_for_cue` intro, main, and victory layer crossfades in `viewer_music`, added live `.acb` combat bark classification and lookup, replaced hard polyphony drops and FIFO sound queue truncation with priority voice stealing, and implemented Wwise RTPC curves, switch containers, surface-material switches, and ray-cast audio occlusion (`UI-D11`, `UI-M14`, `UI-M15`, `UI-M16`).

A combined Phase 3 and Phase 4 sprint on 2026-12-21 implemented and verified `WP-3.5`, `WP-3.6`, and `WP-4.1` through `WP-4.6` (56 findings resolved):

- `WP-3.5` (Combat Styles and Loadouts): keyed `Armory::player` by advanced class, enabled cross-faction Force/Tech combat styles, wired `cmdCommitDiscipline` and `cmdCommitAdvancedClass`, wired `getsHasArmorProficiency`, and implemented Second Combat Style and multi-slot Loadout commands and `.toon` persistence (`CR-D13` through `CR-D17`, `CR-M07`, `CR-M08`).
- `WP-3.6` (Consumables, Relics, Tacticals, and Implants): implemented 8-hour Stims, 15-second Adrenals, once-per-fight 90-second Medpac lockouts with level scaling, proc/click Relics with internal cooldowns, and Tactical/Legendary Implant effects (`SM-D11`, `SM-M05`, `SM-M06`, `SM-M07`, `AC-D12`, `AC-M05`).
- `WP-4.1` (Aggro Radii, BAF, and Perception): added measured `pkg.aggro.npc.*` radii and bring-a-friend bounds, proximity chain pulls, level-difference aggro scaling, facing-cone perception, immediate retaliation on direct threat, and `On Perceive` Hydra events (`AI-D01` through `AI-D05`, `AI-M04`, `AI-M05`, `AI-M07`, `AI-M08`).
- `WP-4.2` (Threat Thresholds, Taunts, and Threat Drops): added 110% melee (`<= 4.0 m`) and 130% ranged (`> 4.0 m`) threat switch and taunt calculations, periodic `threat_multiplier`, `Stat::Threat` heal threat reduction, PvP/DoT/follow-up taunt damage reduction, and threat-drop/wipe execution (`AI-D07`, `AI-D09` through `AI-D15`, `AI-M01` through `AI-M03`).
- `WP-4.3` (NPC Ability Selection and Healing): restored `Entry::chance_weight` (`1..=250`) weighted selection per priority tier, target-HP execute thresholds, `required_toughness` and `active_during_attack_waves` filtering, `DifficultyMode` HP scaling, LoS flank pursuit, and enemy healer ally-heal scans (`AI-D17` through `AI-D21`, `AI-M06`, `AI-M09`).
- `WP-4.4` (Evade, Anchors, and Reset Scrubbing): added Evade damage/CC/threat immunity, patrol `pull_anchor` preservation, combat state scrubbing on leash and defeat, and respawn reset (`AI-D22` through `AI-D26`, `AI-M10`, `AI-M11`).
- `WP-4.5` (Encounter Waves, Event Spawners, and Hydra Triggers): added active-event spawner gating, a limit on how many of an encounter are alive at once, Hydra `Set Attack Wave` and `Reset Encounter`, and `On Survive Combat`, `On Damaged`, `On Encounter Reset`, `On Arrive`, and `On Depart` triggers (`AI-D06`, `AI-M12`, `AI-M13`).
- `WP-4.6` (Area Loot, Group Loot/XP, Corpse Despawn, and Pop Squads): added timed corpse despawn, area loot aggregation, Need/Greed/Pass/Master Looter rolls, group and rested XP modifiers, and `PopBehavior::CombatSquad`/`Quester`/`PvpStandin` with non-lethal clamps (`AI-D27` through `AI-D29`, `AI-M14` through `AI-M16`).

A session on 2026-12-21 closed WP-2.9 and finished the remaining parts of WP-3.4 that were not CR-D11:

- WP-3.4: `CR-M05` is resolved. The remaining discipline getters (`getsDisciplineModifyStatus`, `getsDisciplineAbandonCost`, `getsDisciplineWindowInfo`, `getsPlayerLoadoutDisciplineUtilities`) are wired, the abandon commands are handled as no-ops, and the fallback stubs were removed. `CR-D11` stays open: the Discipline panel entries and `discipline::styles_of` now read `ClassRoster`, but `input::options::LOADOUTS`, `input::options::DISCIPLINES` and `swtor_world::arsenal::CLASS_KITS` remain static. The package stays `in_progress`.
- WP-2.9: `AC-M09` is resolved in code and the package is `implemented`. Guard's gated look records `/24/4` and `/24/6` are played and stopped by range, and Force Barrier's Enduring Bastion charges build on ticks 2, 4 and 6 from per-aura tick counters and a `TickNumber` condition. The viewer visuals were not viewed.
- The 2026-12-20 session also changed WP-3.4 (`CR-D12` and `CR-D20` resolved, Ability Tree utility choices), WP-2.7 (`AE-D11` resolved) and WP-2.9 (Force Barrier tick heal).

This section was last updated on 2026-12-21. At that point, 20 of the 40 work packages had been started:

- 17 work packages are `implemented` (all of phase 1, WP-2.1 through WP-2.6, WP-2.8, WP-2.9, WP-3.2 and WP-3.3).
- 3 are `in_progress` (WP-2.7, WP-3.1 and WP-3.4).
- None is `verified`, because none has been compared with combat in the live game yet.

Of the 229 in-scope findings:

- 85 are `resolved`.
- 10 are `in_progress`.
- 97 are `open`.
- 37 are `blocked_ssd2` (`57` total findings have `requires_ssd2` set to true).

### Phase 1

All seven phase 1 work packages, WP-1.1 through WP-1.7, are `implemented`.

Phase 1 resolved 21 findings: `SM-D01`, `SM-D03` through `SM-D10`, `SM-D15`, `SM-D16`, `SM-D17`, `SM-M01`, `SM-M04`, `SM-M11`, `SM-M12`, `SM-M13`, `CR-D18`, `CR-M04`, `AI-D08` and `AI-D16`. Phase 2's work then resolved two more phase 1 findings, `AE-M05` and `AC-D05`, by acting on flags that phase 1 decoded.

Eight phase 1 findings are partly done and marked `in_progress`:

- `AE-D04`, `AE-M04` and `SM-M03` are decoded from the game data and carried onto the combat definitions, but the combat does not fully act on them yet. Since WP-2.3, abilities with `ablIgnoreAlacrity` keep their base times, but `AE-D04` stays `in_progress` because the sim never speeds aura ticks up with alacrity, so `effIgnoreAlacrity` has nothing to switch off. Work package WP-2.5 covers acting on `AE-M04`. WP-2.3 resolved `AE-M03`.
- `AC-M06` is decoded, and the sim's stacking rules now read it. It stays `in_progress` until tag-based stacking across several targets has been traced on a real ability.
- `SM-D02` is partly done. A player's attacks use the weapon their class kit strikes with at their level, not the weapon in their inventory's main-hand slot.
- `SM-D13` is partly done. The character sheet's Details window shows the player's real ratings, but the sheet's fallback health of 52,295 is unchanged.
- `SM-D14` is partly done. Enemy defense now comes from the emulator's captured enemies, but enemy armor still uses one fixed armor weight and quality for every enemy.

Six phase 1 findings are still `open`:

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

### Phase 2

Phase 2 has seven work packages `implemented` and two `in_progress`.

**WP-2.1, effect condition logic, is `implemented`.** Auras now combine their conditions with the game's postfix logic, so OR, NOT and Else work the same way as in effect scripts. Conditions on a unit's live state, such as being in combat, in cover, stealthed or in range, are checked when the aura lands and before each tick.

- `AC-D01` and `AC-M07` are resolved.
- `AC-D02` is `in_progress`. The IsEnemy and IsFriend conditions still pass when an aura is built, and the visual effect scripts still treat HasAbility and ImmuneByResolve as false.

**WP-2.2, targeting, is `implemented`.** Hostile abilities refuse friendly targets, and friendly abilities refuse hostile ones. Abilities that need line of sight are refused when a wall is in the way. Abilities aimed by facing use the ability's full range and minimum range, and single-target abilities check the target's direction against the ability's firing arc.

- `AE-D05`, `AE-D06`, `AE-M01` and `AE-M05` are resolved.

**WP-2.3, channels, pushback and shared cooldowns, is `implemented`.** A channel runs for its whole channel time and ticks at every whole tick interval up to its end. When its ticking sub-effects also fire on apply, it ticks once more at its start. Telekinetic Throw and Force Lightning hit 4 times over 3 seconds, and Forcequake and Force Storm hit 3 times. Each tick lands the effect's full amount; the old code divided it by the number of ticks. The abilities' tooltip multipliers match these counts for 45 of the 56 player channels in the install.

- `AE-D01`, `AE-D03`, `AE-D07`, `AE-M03` and `AE-U05` are resolved. Damage pushes back only casts with `ablUsesSpellPushback`, by 500 ms a hit up to 1000 ms, which are the game's own `ablPushbackBase` and `ablPushbackLimit`. Cover and the pushback stat at 1.0 stop it. Abilities that share a cooldown timer hold each other for the used ability's cooldown. An off-GCD press during a cast is held in the queue window instead of being refused.
- `AE-U02` is `in_progress`. The game data answers the tick rule, but live combat logs have not confirmed the server's tick offsets. Two kinds of channel disagree with their tooltips: the 1.5 second discipline versions of Telekinetic Throw and Force Lightning count 2 ticks against a tooltip of 4, and Force Choke and Force Stasis tick on their 4 second stun effect.
- Two rules are inferences. A shared timer holds its abilities for the used ability's cooldown, because the timer has no length of its own. The pushback stat at 1.0 is read as full immunity, because a QA test record named `pushback_resist` sets the same value.

**WP-2.4, ground targeting, is `implemented`.** A ground ability can be placed with a reticle, or pressed twice to place it on the current target. The ground point respects the ability's range and minimum range. Area heals now reach every ally in their area, and area attacks reach only enemies.

- `AE-D02`, `AE-D08`, `AE-D09`, `AE-D12`, `AE-D14` and `AE-M02` are resolved. A ground effect with no tick interval in its data now ticks once over its whole duration, instead of once a second. The game data has not yet confirmed this.
- `AE-M09` is `in_progress`. An enemy's cast now shows a warning ring for the whole cast, but only for abilities centered on a point on the ground. Cones and areas around the caster show no warning yet.

**WP-2.5, casting while moving, silence, modal toggles and the focus key, is `implemented`.**

- `AE-M04` is resolved. A cast or channel of an ability marked castable while moving goes on while its user moves or jumps. The player abilities with that mark are Deadly Onslaught, Force Choke, Cascading Debris, Depredating Volts, Artillery Blitz and Force Stasis. An ability that needs a grounded caster is refused while its user is in the air.
- `AE-M08` is resolved. A silence stops its target from using every ability that is not marked usable while silenced, whatever kind of attack it is. The game's own ability check works this way, so the plan's old "Force and tech only" wording was wrong. Among player abilities, only the Sage's and the Sorcerer's Force Barrier carry the mark. Abilities that share a modal group are toggles, and only one of them is on for a user at a time. Every Guard shares one group, each class's stealth has its own, and mounts and the location markers have theirs.
- `AE-D15` is resolved. The game's default bindings put Target Self on F1, the four group members on F2 to F5, and Swap Focus and Primary Target on Alt+F. OpenHero now binds Alt+F to swap the focus and primary targets, and leaves F2 free until it has groups.
- `AC-M04` is `in_progress`. Silence is done. Pacify and disarm effects have not been found in the game data yet.
- Three rules are inferences. A silence breaks a cast under way, as a stun does. A jump does not break a cast that goes on while moving. Using a modal toggle with a cast bar a second time takes it off at once, with no cast.

**WP-2.7, stealth and cover, is `in_progress`.**

- `AE-D10` is resolved. An ability ends its user's stealth when it carries the game's breaks-stealth flag or does damage. The flag covers heals such as Kolto Probe, and harmless openers such as Sleep Dart and Mind Trap lack it. Backstab and Eviscerate lack the flag but do damage, so the damage rule is an inference.
- `AE-M07` is resolved. Enemies notice a stealthed unit by a detection score built from the game's stealth constants, its facing, its rank, both units' levels, and their stealth and detection levels. An enemy checks once every 0.2 to 0.5 seconds. An enemy whose score is at least 25 but under 50 becomes suspicious, stops and turns to watch the stealthed unit. The class stealths give their 15 stealth levels. How the constants combine and what a suspicious enemy does are inferences.
- `AE-D11` is `in_progress`. Taking cover puts on the game's own cover effect, built for the player's kit, so only Snipers and Gunslingers get +20% ranged defense. Attacks whose effects ignore cover get no cover penalty. Interrupts now respect immunity from the game data, so Polarity Shift and the cover effect's Unshakable stop them. What puts Unshakable and full pushback resistance on a unit in cover is not in the player records, and directional cover is not in the data.
- `AE-M06` is `resolved` in code, but it has not been tested in the game yet. Since 29 December 2026 each area's cover points are loaded from its room files, and Snipers and Gunslingers roll to them. The cover poses, the slide sound and the dust play. The search for a nearby point and the roll range run on SWTOR's server, so the 15 m range, the roll speed and the protected angle of 90 degrees to each side are inferred. Low cover also hides a unit in cover from its enemies, at an inferred height of 0.8 m. [`ACTION-CAMERA-DESIGN.md`](../ACTION-CAMERA-DESIGN.md#cover) lists every inferred value.

**WP-2.6, projectile timing, is `implemented`.** The client keeps a combat event that belongs to a projectile until that projectile collides, and only then plays it. OpenHero now does the same. The sim still lands the damage at its own flight time, so health, threat and the combat log change then. What the player sees of the hit waits for the visual bolt: the target's hit effects, its reaction, its death, the resisted sound and the damage number. The hit's result still goes to the scripts of the use at once, because those scripts can choose their launch by the result.

- `AE-D13` is resolved.
- A hit is matched to its bolt by caster, ability and target, oldest first, because OpenHero's fight has no transaction numbers.
- Three rules are inferences. A hit whose bolt never launches is shown after 6 seconds, which is the client's longest flight plus the 1 second it keeps a constant-time projectile. A bolt that lands before the sim's hit waits 2 seconds for it. The combat log and the chat's combat lines stay on the sim's time.

**WP-2.8, Resolve, Boss Immunity and knockdowns, is `implemented`.**

- `AC-D10`, `AC-D11`, `AC-D16`, `AC-M03` and `AC-M08` are resolved. The Resolve bar fills for enemies as well as players. It overflows into a longer immunity, and it waits 5 seconds after filling before it drains. Champions and bosses spawn with Boss Immunity, and the target frame shows it. Knockdowns are a sim state. Reviving a unit removes its auras and empties its Resolve.
- `AC-D08` is resolved. Knockbacks respect cover, Boss Immunity and Resolve immunity, and they add Resolve. A knockback is a ballistic throw from its record's momentum and pitch under the client's gravity of 25 m/s², so Force Push throws 12 m in 0.59 seconds. The launch speed for each point of momentum is an estimate. Knockbacks in records that act at once, such as Force Wave, Overload and Quick Shot, now happen, and a rank check on the way to a record stays with it.
- `AC-D09` is resolved. The old slow and guard fields are gone, and a slow or guard without effect records goes on as an aura. Additive speed changes such as Swiftness add to the strongest speed buff.
- `AC-D15` is resolved. The action-style block and stagger are an intentional option that SWTOR does not have. They are off by default, and SWTOR's own combat refuses to raise a block.
- A root no longer fills Resolve. A root and the slow the same ability leaves now follow their records' Resolve gate, so the root goes on only while the target is not immune and the slow only while it is.

The Resolve rates come from community sources: 25 points a second while draining, 100 a second for the white bar, and a grace time of 5 seconds. WP-6.3 still has to check them against the game.

**WP-2.9, auras, Guard and the player's kit, is `in_progress`.**

- `AC-D03`, `AC-D05`, `AC-M01` and `AC-M02` are resolved. The player's kit keeps Guard, cleanses, stun breakers, mezzes, threat drops and class buffs. Aura stacking respects the game's by-caster, by-tag and multi-target limits. Cleanses remove debuffs of their own category, and stun breakers can be used while stunned.
- `AC-D04` is resolved. Guard's protection on the ward goes on from its record. The ward takes 5% less damage and makes 25% less threat. Half of each hit from an enemy player goes to the guardian within 15 meters, and hits from enemies with an AI are not split. OpenHero has no PvP zones, so an enemy player is a hostile unit without an AI.
- `AC-M09` is `in_progress` (branch `combat-p3/resources`). Guard's looping looks on the ward and the guardian hold while the guard lasts. When the guardian is more than 15 m away, the ward's buff shows Guard's out-of-range record `/24/5` (`guard_desat` icon and "Out of range." text). The two look records (`/24/4`, `/24/6`) still do not play by range.
- Heal-over-time ticks roll critical hits (branch `combat-p3/resources`).
- A channel's own state record is an aura that lasts while the channel runs. Force Barrier is now built: rooted, immune to damage and tagged effects, and its debuff dispel (branch `combat-p3/resources`). Its per-tick heal and Enduring Bastion charges are still not built.

**WP-3.1, class resources, is `in_progress` on branch `combat-p3/resources`.**

- `CR-D01`, `CR-D03`, `CR-D04`, `CR-D06` and `CR-D07` are resolved. The resource enum is split into Force (600 or 100 max), Rage, Focus, Energy, Heat and Cells. Energy and Heat take three thresholds and four regen rates, scaled by Alacrity. Heat is an inverted 0..100 pool. The HUD gets its own style code per resource and shows the Trooper's pool as 12 cells. The player's cost slots follow the ability's cost kind.
- `CR-D05` is resolved. The Trooper bar shows its discipline's ammo style: Plasma (6) for Plasmatech and Assault Specialist, Ion (7) for Shield Specialist, Armor-piercing (8) for Gunnery and Tactics, and Normal (9) for Combat Medic and the default. The mapping for Combat Support, High Energy and Hyper Assault Cells is inferred from the cell names and clips.
- `AC-D14` is still open. The out-of-combat regen constants are server-tuned, and Sprint is still a movement override rather than an aura built from `abl.player.sprint/30/3`.

**WP-3.2, secondary class resource stacks, is `implemented` on branch `combat-p3/resources`.**

- `CR-M01` and `CR-M02` are resolved. `sim::Unit` holds a stack pool for Centering/Fury (0..30), Upper Hand/Tactical Advantage (0..3), Supercharge (0..10) and Energy Lode (0..4). `AbilityDef.stack_cost` gates and spends them (`Refusal::Stacks`), and `stack_gain` adds them when used. `arsenal::player_kit` sets these from the class: Focus/Rage spenders build Centering or Fury and the 30-stack abilities spend all of it; Blaster Whip and Backstab grant Upper Hand and Sucker Punch and Laceration spend one; Supercharged Cell and Gas need 10 Supercharge; Cell Burst and Energy Burst spend an Energy Lode. The build rates for Supercharge and Energy Lode are inferred.

**WP-3.3, discipline packages and tank stances, is `implemented` on branch `combat-p3/resources`.**

- `CR-D08` is resolved. The six tank stances carry Threat +2000 in their auras, so a player in one makes three times threat.
- `CR-D09` is resolved. `player_kit` loads the discipline's `_mods` package (Operative Medic uses `medicine_mods`) and the advanced class's `utility` package. Choosing individual tiers and utilities belongs to WP-3.4; for now every ability in those packages is loaded up to the player's level.
- `CR-D10` is resolved. `player_kit` fills the condition context with class, advanced class, discipline, faction, level and known abilities.
- `CR-D19` is resolved. Mission reward conditions get class, advanced class, discipline, faction, the player's level, worn and carried item record ids, and the record ids of the abilities and talents in the player's kit. Achievements stay empty because OpenHero has no achievement system.
- `CR-M06` is resolved. `talent_aura` maps all 23 `STAT_*` ids that `tal.*` modifiers use. The last seven are area radius (104, +1 m to Flame Sweep and Explosive Surge), conditional damage (220 below 30% target health, 221 against bleeding targets, 250 against burning targets, 389 against targets with reduced accuracy) and lifesteal (391 adds its share, 392 multiplies it). `Damage` now carries `HealthStealPercentage`, so Leeching Strike and similar actions heal their attacker for their share of the damage dealt, on hits and over-time ticks. A level 75 census of all class packages shows no unplayed modifiers.
- `AC-D06`, `AC-D07` and `AC-M10` are resolved. Damage over time takes the damage type its record names. An absorb counts its healing-power coefficient times the caster's bonus healing, and only Saber Ward-like absorbs are limited to Force and tech attacks. An over-time tick reads the caster's talents for its ability at each tick, which is an inference.

## Validation Command

Run the validation script from any working directory to check all invariants before and after updating `plan.json`:

```bash
python3 docs/combat-parity-plan/validate.py
```
