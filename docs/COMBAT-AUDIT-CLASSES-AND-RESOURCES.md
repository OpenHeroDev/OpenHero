# Classes and Resources Combat Parity Audit

This document audits OpenHero parity against Star Wars The Old Republic (SWTOR) across origin stories, combat styles, disciplines, primary resource pools, secondary class stacks, stances, utility trees, combat style switching, loadouts, and discipline role matching. The audit compares clean-room SWTOR behavioral rules against the Rust implementation on the `main` branch of OpenHero.
> This is a record, not the current state. The audit was made by 16 December 2026. Source paths were updated after the crates were split, and line numbers are from the audit date. [The parity plan](combat-parity-plan/README.md) lists the status of each `CR` finding: 28 are resolved in code, 4 wait for a game install. Current docs: [Status](STATUS.md), [How combat and movement work](GAMEPLAY.md). The fixed `CLASS_KITS` table is gone; classes now come from the install's records.
## Scope and Inspected Modules

This audit inspects all primary and secondary OpenHero Rust modules governing class definitions, combat styles, disciplines, resource pools, secondary stacks, stances, utility passives, HUD state, and mission reward filtering. Visual effect playback and particle systems are excluded from this audit.

| Tier | File Path | Inspected Role |
| --- | --- | --- |
| Primary | `crates/swtor_combat_data/src/classes.rs` | Loads 8 base classes, 16 advanced classes, and 48 disciplines via `ClassRoster::load`. |
| Primary | `crates/swtor_combat_data/src/loadout.rs` | Reads `apc.*` ability lists, `Entry` records, and `tal.*` modifiers in `entries`, `merged`, `talents`. |
| Primary | `crates/swtor_combat_data/src/arsenal.rs` | Defines `CLASS_KITS`, `Resource`, `Weapon`, `Practice`, and `player_kit`. |
| Primary | `crates/openhero/src/charselect.rs` | Defines 8 `CLASSES`, `Toon` persistence, `kit_indices`, `kit_of_style`, and `play`. |
| Primary | `crates/openhero/src/ccs.rs` | Defines 8 `ORIGINS`, 16 `STYLES`, `styles_for`, character creation picks, and `create_toon`. |
| Primary | `crates/openhero/src/flash/discipline.rs` | Serves `getsActiveDisciplineInfo`, `getsAvailableCombatStyles`, `getsDisciplineSelectionInfoByAdvancedClass`, and `getsPlayerLoadouts`. |
| Primary | `crates/openhero/src/flash/mission_reward.rs` | Builds `RewardPlayer::context` and filters rewards in `resolve_queued_reward`. |
| Secondary | `crates/sim/src/lib.rs` | Runs `Unit.resource`, `Unit.tank_stance`, `Unit.out_of_combat_drain`, `cost_of`, and `record_damage_threat`. |
| Secondary | `crates/sim/src/aura.rs` | Evaluates `AuraDef` charges, `Deed::Resource`, `MetaStat`, and `On` reactions. |
| Secondary | `crates/sim/src/tuning.rs` | Defines `OUT_OF_COMBAT_DELAY_MS` (`5000`) and `OUT_OF_COMBAT_FOCUS_DRAIN` (`40`). |
| Secondary | `crates/play/src/rotation.rs` | Defines `Priority`, `View::resource`, and `Condition::ResourceAtLeast` / `ResourceBelow`. |
| Secondary | `crates/swtor_prep/src/combat.rs` | Implements `Pool`, `Stacks`, and `ThreatRules` (`tank_stance: 250`). |
| Secondary | `crates/swtor_prep/src/stats.rs` | Computes `SwtorStats::force_pool` and `Curves::from_derived`. |
| Secondary | `crates/swtor_combat_data/src/abilities.rs` | Parses `ablForceCost`, `ablEnergyCost`, and `action_point_cost` in `Ability::cost`. |
| Secondary | `crates/swtor_combat_data/src/combat.rs` | Converts ability costs and gains into `sim::AbilityDef` in `definition`. |
| Secondary | `crates/swtor_combat_data/src/auras.rs` | Maps `tal.*` modifiers in `talent_aura` and effect deeds in `deeds_of`. |
| Secondary | `crates/swtor_combat_data/src/conditions.rs` | Evaluates `cnd.*` trees against `PlayerContext` and maps `discipline_record`. |
| Secondary | `crates/swtor_story/src/quest_rewards.rs` | Evaluates item eligibility in `RewardItem::is_for`. |
| Secondary | `crates/viewer_combat/src/armory.rs` | Caches kits in `Armory::player_kit`, equips `arm_player`, and swaps kits in `swap_loadout`. |
| Secondary | `crates/openhero/src/hud_bridge.rs` | Maps `Resource` to HUD styles in `flash_feed` and routes bar slot cost fields. |
| Secondary | `crates/openhero/src/flash/commands.rs` | Handles `cmdSelectDiscipline`, `cmdCommitDiscipline`, `openhero_loadout`, and `openhero_discipline`. |
| Secondary | `crates/openhero/src/flash/panels_sync.rs` | Pushes `getsAvailableCombatStyles`, `getsActiveDisciplineInfo`, and `set_disciplines`. |
| Secondary | `crates/openhero/src/flash/panel_data.rs` | Builds options-backed discipline rows in `build_discipline_entries`. |
| Secondary | `crates/openhero/src/flash/sync.rs` | Invokes `onChangedPlayerEnergyStyle` and `setCharacterResourceStyle`. |
| Secondary | `crates/flash_hud/src/ext/gets_general.rs` | Returns default values for unhandled discipline, utility, and loadout queries. |
| Secondary | `crates/flash_hud/src/ext/gets_character.rs` | Returns character sheet slots (`15` slots) and `getsHasArmorProficiency`. |
| Secondary | `crates/flash_hud/src/hsl_enums.rs` | Defines `EQUIP_SLOT_*` constants and `CON_DRAGGER_*` constants. |
| Secondary | `crates/flash_hud/src/bridge.rs` | Queues discipline commands and defaults `getsPlayerActiveLoadoutName`. |
| Secondary | `crates/input/src/options.rs` | Hardcodes 8 `LOADOUTS` and 48 `DISCIPLINES`. |
| Secondary | `crates/fmt_swtor/src/gom/known.rs` | Decodes `ClassRecord` and `DisciplineRecord` from GOM prototypes. |

## SWTOR Reference Rules

SWTOR reference mechanics derive from the M1 clean-room binary and ActionScript baseline (`COMBAT-GAMEPLAY-BINARY-REFERENCE.md` and `ui-hud-as2-spec.json`), local GOM census records (`fields-by-kind.txt`, `ABILITY-PACKAGES.md`, and `OpenHero-ability-map.md`), and documented 7.x game rules. Unconfirmed server-side formulas and constants are marked `[UNVERIFIED]`.

### Origin Stories and Combat Styles

SWTOR 7.x separates 8 Origin Stories (`class.pc.*`) from 16 Combat Styles (`class.pc.advanced.*`) and 48 Disciplines (`dis.*`). Each Origin Story determines the character's narrative campaign, ship, starting planet, and Force versus Tech eligibility.

1. Force Origin Stories are Jedi Knight (`jedi_knight`), Jedi Consular (`jedi_consular`), Sith Warrior (`sith_warrior`), and Sith Inquisitor (`sith_inquisitor`). Any Force Origin may select from all 8 Force Combat Styles, subject to alignment legacy unlocks (`chrAdvancedClassRequirementLegacyUnlock` for opposite-faction styles).
2. Tech Origin Stories are Trooper (`trooper`), Smuggler (`smuggler`), Bounty Hunter (`bounty_hunter`), and Imperial Agent (`agent`). Any Tech Origin may select from all 8 Tech Combat Styles freely without faction restrictions.

| Combat Style | GOM Advanced Key | Faction Origin | Armor Proficiency | Weapons | Available Roles | Mirror Style |
| --- | --- | --- | --- | --- | --- | --- |
| Guardian | `guardian` | Jedi Knight | Heavy | Single Lightsaber and Focus or Shield | Tank, DPS | Juggernaut |
| Sentinel | `sentinel` | Jedi Knight | Medium | Dual Lightsabers | DPS | Marauder |
| Sage | `force_wizard` | Jedi Consular | Light | Single Lightsaber and Focus | Healer, DPS | Sorcerer |
| Shadow | `shadow` | Jedi Consular | Light | Double-Bladed Lightsaber and Focus or Shield | Tank, DPS | Assassin |
| Vanguard | `specialist` | Trooper | Heavy | Blaster Rifle and Generator or Shield | Tank, DPS | Powertech |
| Commando | `commando` | Trooper | Heavy | Assault Cannon and Generator | Healer, DPS | Mercenary |
| Gunslinger | `gunslinger` | Smuggler | Medium | Dual Blaster Pistols | DPS | Sniper |
| Scoundrel | `scoundrel` | Smuggler | Medium | Single Blaster Pistol and Scattergun | Healer, DPS | Operative |
| Juggernaut | `juggernaut` | Sith Warrior | Heavy | Single Lightsaber and Focus or Shield | Tank, DPS | Guardian |
| Marauder | `marauder` | Sith Warrior | Medium | Dual Lightsabers | DPS | Sentinel |
| Sorcerer | `sorcerer` | Sith Inquisitor | Light | Single Lightsaber and Focus | Healer, DPS | Sage |
| Assassin | `assassin` | Sith Inquisitor | Light | Double-Bladed Lightsaber and Focus or Shield | Tank, DPS | Shadow |
| Powertech | `powertech` | Bounty Hunter | Heavy | Single Blaster Pistol and Generator or Shield | Tank, DPS | Vanguard |
| Mercenary | `mercenary` | Bounty Hunter | Heavy | Dual Blaster Pistols | Healer, DPS | Commando |
| Sniper | `sniper` | Imperial Agent | Medium | Sniper Rifle and Vibroknife | DPS | Gunslinger |
| Operative | `operative` | Imperial Agent | Medium | Blaster Rifle and Vibroknife | Healer, DPS | Scoundrel |

### Complete Discipline Roster

Every Combat Style owns 3 Disciplines stored as 48 `dis.*` records in GOM (`disDisciplineRole`, `disDisciplineOffRole`, `disDisciplinePackageIds`, `disDisciplineUtilityPackageId`, and `disDisciplineUnlockLevelToListOfUtilityChoices`). Each Combat Style draws abilities from `apc.<class>.base`, `apc.<class>.<adv>.base`, `apc.<class>.<adv>.utility`, `apc.<class>.<adv>.<disc>`, and `apc.<class>.<adv>.<disc>_mods`.

| Origin Class | Combat Style | Discipline | Role | `apc` Discipline Package | `apc` Mods Package |
| --- | --- | --- | --- | --- | --- |
| `jedi_knight` | Guardian | Defense | Tank | `apc.jedi_knight.guardian.defense` | `apc.jedi_knight.guardian.defense_mods` |
| `jedi_knight` | Guardian | Focus | DPS | `apc.jedi_knight.guardian.focus` | `apc.jedi_knight.guardian.focus_mods` |
| `jedi_knight` | Guardian | Vigilance | DPS | `apc.jedi_knight.guardian.vigilance` | `apc.jedi_knight.guardian.vigilance_mods` |
| `jedi_knight` | Sentinel | Combat | DPS | `apc.jedi_knight.sentinel.combat` | `apc.jedi_knight.sentinel.combat_mods` |
| `jedi_knight` | Sentinel | Concentration | DPS | `apc.jedi_knight.sentinel.concentration` | `apc.jedi_knight.sentinel.concentration_mods` |
| `jedi_knight` | Sentinel | Watchman | DPS | `apc.jedi_knight.sentinel.watchman` | `apc.jedi_knight.sentinel.watchman_mods` |
| `jedi_consular` | Sage | Seer | Healer | `apc.jedi_consular.sage.seer` | `apc.jedi_consular.sage.seer_mods` |
| `jedi_consular` | Sage | Telekinetics | DPS | `apc.jedi_consular.sage.telekinetics` | `apc.jedi_consular.sage.telekinetics_mods` |
| `jedi_consular` | Sage | Balance | DPS | `apc.jedi_consular.sage.balance` | `apc.jedi_consular.sage.balance_mods` |
| `jedi_consular` | Shadow | Kinetic Combat | Tank | `apc.jedi_consular.shadow.combat` | `apc.jedi_consular.shadow.combat_mods` |
| `jedi_consular` | Shadow | Infiltration | DPS | `apc.jedi_consular.shadow.infiltration` | `apc.jedi_consular.shadow.infiltration_mods` |
| `jedi_consular` | Shadow | Serenity | DPS | `apc.jedi_consular.shadow.serenity` | `apc.jedi_consular.shadow.serenity_mods` |
| `trooper` | Vanguard | Shield Specialist | Tank | `apc.trooper.specialist.shield_specialist` | `apc.trooper.specialist.shield_specialist_mods` |
| `trooper` | Vanguard | Tactics | DPS | `apc.trooper.specialist.tactics` | `apc.trooper.specialist.tactics_mods` |
| `trooper` | Vanguard | Plasmatech | DPS | `apc.trooper.specialist.plasmatech` | `apc.trooper.specialist.plasmatech_mods` |
| `trooper` | Commando | Combat Medic | Healer | `apc.trooper.commando.combat_medic` | `apc.trooper.commando.combat_medic_mods` |
| `trooper` | Commando | Gunnery | DPS | `apc.trooper.commando.gunnery` | `apc.trooper.commando.gunnery_mods` |
| `trooper` | Commando | Assault Specialist | DPS | `apc.trooper.commando.assault_specialist` | `apc.trooper.commando.assault_specialist_mods` |
| `smuggler` | Gunslinger | Sharpshooter | DPS | `apc.smuggler.gunslinger.sharpshooter` | `apc.smuggler.gunslinger.sharpshooter_mods` |
| `smuggler` | Gunslinger | Saboteur | DPS | `apc.smuggler.gunslinger.saboteur` | `apc.smuggler.gunslinger.saboteur_mods` |
| `smuggler` | Gunslinger | Dirty Fighting | DPS | `apc.smuggler.gunslinger.dirty_fighting` | `apc.smuggler.gunslinger.dirty_fighting_mods` |
| `smuggler` | Scoundrel | Sawbones | Healer | `apc.smuggler.scoundrel.sawbones` | `apc.smuggler.scoundrel.sawbones_mods` |
| `smuggler` | Scoundrel | Scrapper | DPS | `apc.smuggler.scoundrel.scrapper` | `apc.smuggler.scoundrel.scrapper_mods` |
| `smuggler` | Scoundrel | Ruffian | DPS | `apc.smuggler.scoundrel.ruffian` | `apc.smuggler.scoundrel.ruffian_mods` |
| `sith_warrior` | Juggernaut | Immortal | Tank | `apc.sith_warrior.juggernaut.immortal` | `apc.sith_warrior.juggernaut.immortal_mods` |
| `sith_warrior` | Juggernaut | Rage | DPS | `apc.sith_warrior.juggernaut.rage` | `apc.sith_warrior.juggernaut.rage_mods` |
| `sith_warrior` | Juggernaut | Vengeance | DPS | `apc.sith_warrior.juggernaut.vengeance` | `apc.sith_warrior.juggernaut.vengeance_mods` |
| `sith_warrior` | Marauder | Annihilation | DPS | `apc.sith_warrior.marauder.annihilation` | `apc.sith_warrior.marauder.annihilation_mods` |
| `sith_warrior` | Marauder | Carnage | DPS | `apc.sith_warrior.marauder.carnage` | `apc.sith_warrior.marauder.carnage_mods` |
| `sith_warrior` | Marauder | Fury | DPS | `apc.sith_warrior.marauder.fury` | `apc.sith_warrior.marauder.fury_mods` |
| `sith_inquisitor` | Assassin | Darkness | Tank | `apc.sith_inquisitor.assassin.darkness` | `apc.sith_inquisitor.assassin.darkness_mods` |
| `sith_inquisitor` | Assassin | Deception | DPS | `apc.sith_inquisitor.assassin.deception` | `apc.sith_inquisitor.assassin.deception_mods` |
| `sith_inquisitor` | Assassin | Hatred | DPS | `apc.sith_inquisitor.assassin.hatred` | `apc.sith_inquisitor.assassin.hatred_mods` |
| `sith_inquisitor` | Sorcerer | Corruption | Healer | `apc.sith_inquisitor.sorcerer.corruption` | `apc.sith_inquisitor.sorcerer.corruption_mods` |
| `sith_inquisitor` | Sorcerer | Lightning | DPS | `apc.sith_inquisitor.sorcerer.lightning` | `apc.sith_inquisitor.sorcerer.lightning_mods` |
| `sith_inquisitor` | Sorcerer | Madness | DPS | `apc.sith_inquisitor.sorcerer.madness` | `apc.sith_inquisitor.sorcerer.madness_mods` |
| `bounty_hunter` | Powertech | Shield Tech | Tank | `apc.bounty_hunter.powertech.shield_tech` | `apc.bounty_hunter.powertech.shield_tech_mods` |
| `bounty_hunter` | Powertech | Advanced Prototype | DPS | `apc.bounty_hunter.powertech.advanced_prototype` | `apc.bounty_hunter.powertech.advanced_prototype_mods` |
| `bounty_hunter` | Powertech | Pyrotech | DPS | `apc.bounty_hunter.powertech.pyrotech` | `apc.bounty_hunter.powertech.pyrotech_mods` |
| `bounty_hunter` | Mercenary | Bodyguard | Healer | `apc.bounty_hunter.mercenary.bodyguard` | `apc.bounty_hunter.mercenary.bodyguard_mods` |
| `bounty_hunter` | Mercenary | Arsenal | DPS | `apc.bounty_hunter.mercenary.arsenal` | `apc.bounty_hunter.mercenary.arsenal_mods` |
| `bounty_hunter` | Mercenary | Innovative Ordnance | DPS | `apc.bounty_hunter.mercenary.innovative_ordnance` | `apc.bounty_hunter.mercenary.innovative_ordnance_mods` |
| `agent` | Operative | Medic | Healer | `apc.agent.operative.medic` | `apc.agent.operative.medicine_mods` |
| `agent` | Operative | Concealment | DPS | `apc.agent.operative.concealment` | `apc.agent.operative.concealment_mods` |
| `agent` | Operative | Lethality | DPS | `apc.agent.operative.lethality` | `apc.agent.operative.lethality_mods` |
| `agent` | Sniper | Marksmanship | DPS | `apc.agent.sniper.marksmanship` | `apc.agent.sniper.marksmanship_mods` |
| `agent` | Sniper | Engineering | DPS | `apc.agent.sniper.engineering` | `apc.agent.sniper.engineering_mods` |
| `agent` | Sniper | Virulence | DPS | `apc.agent.sniper.virulence` | `apc.agent.sniper.virulence_mods` |

Notice two GOM naming exceptions verified in `OpenHero-ability-map.md`, `crates/openhero/src/flash/discipline.rs`, and `crates/swtor_combat_data/src/conditions.rs`. First, Operative Medic pairs `apc.agent.operative.medic` with `apc.agent.operative.medicine_mods`. Second, `conditions::discipline_record` maps Powertech Pyrotech to `dis.powertech.firebug`, while `discipline::record_key` maps Sage to `class.pc.advanced.force_wizard`.

### Primary Resource Mechanics and HUD Enums

ActionScript enumerations in `ui-hud-as2-spec.json` define 9 `ENERGY_STYLE_*` resource bar presentations and 5 `ENERGY_REGEN_*` regeneration indicators.

1. `ENERGY_STYLE_FORCE` (`1`) covers both Force caster pools. Sage and Sorcerer operate on a `600` maximum Force pool (`600` baseline in 7.x after passive capacity expansion) with flat regeneration (`8` Force per second `[UNVERIFIED]`) scaled by Alacrity and supported by active health-to-Force conversion (`Vindicate` / `Consuming Darkness`) and discipline Force-return procs. Shadow and Assassin operate on a `100` maximum Force pool with higher passive regeneration (`10` Force per second `[UNVERIFIED]`, scaled by Alacrity and stealth/discipline passives).
2. `ENERGY_STYLE_FOCUS` (`2`) for Guardian and Sentinel and `ENERGY_STYLE_RAGE` (`3`) for Juggernaut and Marauder operate on a `0..12` builder-spender scale. Characters enter combat with `0` Focus or Rage, build points via `action_point_gain` (`effAction` opcode `14`), spend points via `action_point_cost`, and decay Focus or Rage gradually after leaving combat (`[UNVERIFIED]` exact out-of-combat grace delay and decay tick rate).
3. `ENERGY_STYLE_ENERGY` (`4`) covers Smuggler (`Gunslinger`, `Scoundrel`) and Agent (`Sniper`, `Operative`) on a `0..100` pool starting at `100`. Passive regeneration follows four efficiency tiers mapped to `ENERGY_REGEN_FAST` (`4`, `>=60%` at `5/s`), `ENERGY_REGEN_MODERATE` (`3`, `40%..59%` at `3/s`), `ENERGY_REGEN_SLOW` (`2`, `20%..39%` at `2/s`), and `ENERGY_REGEN_VERY_SLOW` (`1`, `<20%` `[UNVERIFIED]` exact rate), all scaled proportionally by Alacrity (`RTG_ENERGY_REGEN`, `CBT_TECH_ENERGY_REGEN_RATE`).
4. `ENERGY_STYLE_HEAT` (`5`) covers Bounty Hunter (`Mercenary`, `Powertech`) on an inverted `0..100` scale starting at `0`. Abilities add Heat toward the `100` cap rather than subtracting from it, and passive Heat dissipation operates in four inverse brackets (`0..39` fastest `5/s`, `40..59` moderate `3/s`, `60..79` slow `2/s`, `80..100` stalled `[UNVERIFIED]` bottom rate), scaled by Alacrity and vented actively by `Vent Heat`.
5. `ENERGY_STYLE_AMMO_PLASMA` (`6`), `ENERGY_STYLE_AMMO_ION` (`7`), `ENERGY_STYLE_AMMO_AP` (`8`), and `ENERGY_STYLE_AMMO_NORMAL` (`9`) cover Trooper (`Commando`, `Vanguard`). Trooper Energy Cells display as `12` discrete cells in the HUD (or `100` internal points) and regenerate across the same four percentage brackets (`>=60%`, `40%..59%`, `20%..39%`, `<20%`) with Alacrity scaling and `Recharge Cells`.

### Secondary Stacks and Stances

SWTOR 7.x integrates class-specific secondary stacks and converted passive stances across Combat Styles.

1. Sentinel (`Centering`) and Marauder (`Fury`) build up to `30` stacks (`abl.jedi_knight.centering`) from Focus/Rage spenders and kills, then consume all `30` stacks to activate `Zen` / `Berserk`, `Transcendence` / `Predation`, or `Inspiration` / `Bloodthirst`.
2. Scoundrel (`Upper Hand`) and Operative (`Tactical Advantage`) generate up to `3` timed stacks (`abl.smuggler.upper_hand`, `abl.agent.tactical_advantage`) and consume one stack to cast burst or healing spenders.
3. Commando and Mercenary build up to `10` stacks of `Supercharge` (`abl.trooper.supercharge`, `abl.bounty_hunter.supercharge`) to enable `Supercharged Cell` / `Supercharged Gas` / `Supercharged Kolto` / `Supercharged Celerity`.
4. Kinetic Combat Shadow and Darkness Assassin stack `Harnessed Shadows` or `Harnessed Darkness` to empower `Cascading Debris` or `Depredating Volts`. Tactics Vanguard and Advanced Prototype Powertech build `Energy Lodes` up to `4` stacks to empower `Cell Burst` or `Energy Burst`. Other disciplines rely on buff-tracked stacks including `Telekinetic Momentum`, `Static Surge`, and `Tactical Critical`.
5. Beginning in SWTOR 5.0 and continuing through 7.x, stances, forms, techniques, charges, cells, and gas cylinders are passive traits granted automatically by the active Discipline rather than toggleable GCD abilities (`Soresu Form`, `Shien Form`, `Ataru Form`, `Juyo Form`, `Shii-Cho Form`, `Combat Technique`, `Force Technique`, `Shadow Technique`, `Dark Charge`, `Lightning Charge`, `Surging Charge`, `Ion Cell`, `Plasma Cell`, `Armor-Piercing Cell`, `Combat Support Cell`, `Ion Gas Cylinder`, `Combustible Gas Cylinder`, `High Velocity Gas Cylinder`, `Combat Support Cylinder`). Tank stances (`Soresu Form`, `Combat Technique`, `Dark Charge`, `Ion Cell`, `Ion Gas Cylinder`) grant substantial threat amplification (`~2:1` or higher `[UNVERIFIED]`), shield/armor/mitigation boosts, and off-spec Guard eligibility.

### Ability Trees, Combat Style Switching, and Loadouts

SWTOR 7.x progression and switching follow four structural rules documented in `fields-by-kind.txt`, `OpenHero-ability-map.md`, and `ui-hud-as2-spec.json`.

1. Each Discipline exposes 8 Ability Tree choice tiers unlocked at levels `23`, `27`, `39`, `43`, `51`, `64`, `68`, and `73` (`disDisciplineUnlockLevelToListOfUtilityChoices`), mapping bitmasks to unlocked passives or active abilities (`disDisciplineUtilityBitToUnlockedAsset`, `disDisciplineUnlockLevelToDefaultUtilityBit`, `disDisciplineUtilityPackageId`), stored in `apc.<class>.<adv>.utility` and `apc.<class>.<adv>.<disc>_mods`.
2. Combat Style switching (`cmdCommitAdvancedClass`, `cmdCommitDiscipline`, `cmdsSetDisciplineChoice`, `cmdCommitDisciplineUtilities`, `cmdResetDisciplineUtilities`) lets subscribers maintain up to 2 Combat Styles within their Force or Tech category and switch disciplines out of combat (or in-field with the Field Respecialization perk).
3. Loadouts (`getsPlayerLoadouts`, `cmdCreateNewLoadout`, `cmdLoadLoadout`, `cmdLoadPlayerLoadout`, `cmdRequestSwapReadyLoadout`) store the active Combat Style, Discipline, Ability Tree selections, Quickbar layout, equipped gear, and outfit together.
4. Mission reward filtering (`qstRewardsInfoPrototype`) evaluates character class, advanced class (`chrAdvancedClass*`), discipline (`dis.*`), level, faction, and `cnd.*` trees before presenting class-appropriate and role-appropriate gear.

## OpenHero Runtime Pipeline

OpenHero loads class, combat style, discipline, resource, and reward data across five runtime chains spanning `fmt_swtor`, `swtor_world`, `swtor_prep`, `sim`, `flash_hud`, and `openhero`.

### GOM Roster and Package Loading Chain

1. `fmt_swtor::gom::known::ClassRecord` (`crates/fmt_swtor/src/gom/known.rs:3238-3285`) decodes `CHR_CLASS_DATA_NAME`, `CHR_CLASS_DATA_NAME_ID`, `CHR_ADV_CLASS_DATA_NAME_ID`, `CHR_ADV_CLASS_DATA_PUBLIC_NAME`, `CHR_ADV_CLASS_DEFAULT_STORY_CLASS_ID`, `CHR_CLASS_DATA_POOL_PKG_ID`, `CHR_CLASS_DATA_MOVEMENT_PACKAGE`, `CHR_CLASS_DATA_PREFER_RANGED`, `CHR_ADV_CLASS_DATA_WEAPON_LOCKBOX`, `CHR_ADV_CLASS_DATA_ICON`, `CHR_ADV_CLASS_DATA_TANK`, `CHR_ADV_CLASS_DATA_HEALER`, and `CHR_ADV_CLASS_DATA_DPS`.
2. `fmt_swtor::gom::known::DisciplineRecord` (`crates/fmt_swtor/src/gom/known.rs:3289-3318`) decodes `DIS_DISCIPLINE_PACKAGE_NAME`, `DIS_DISCIPLINE_TAB_NAME`, `DIS_DISCIPLINE_UI_ICON`, `DIS_DISCIPLINE_ROLE`, `DIS_DISCIPLINE_IS_RANGED`, `DIS_DISCIPLINE_USES_TECH`, and `DIS_DISCIPLINE_PACKAGE_IDS`.
3. `swtor_world::classes::ClassRoster::load` (`crates/swtor_combat_data/src/classes.rs:123-230`) loads 8 `BaseClass` entries, 16 `AdvancedClass` entries, and 48 `Discipline` entries from `class.*` and `dis.*` records with 10 `.stb` string tables.
4. `swtor_world::arsenal::player_kit` (`crates/swtor_combat_data/src/arsenal.rs:571-699`) reads only three `apc.*` packages (`kit.base()`, `kit.package()`, and `kit.discipline_package(key)`), resolves `talents` up to `level`, constructs a partial `PlayerContext` (`discipline_id`, `level`, `abilities`), evaluates `HasAbility`, `IsDiscipline`, and `PassesConditional`, converts abilities through `combat::definition`, and builds permanent passive `AuraDef` entries via `auras::passives` and `auras::talent_aura`.
5. `swtor_world::auras::talent_aura` (`crates/swtor_combat_data/src/auras.rs:1402-1454`) translates 22 `STAT` IDs (`62`, `64`, `65`, `66`, `68`, `69`, `70`, `71`, `79`, `83`, `114`, `116`, `120`, `122`, `129`, `130`, `133`, `135`, `228`, `229`, `232`, `233`) into `sim::aura::MetaMod` entries on `tal.talents` and records all remaining `STAT` numbers into `unplayed`.
6. `openhero::armory::Armory::player_kit` (`crates/viewer_combat/src/armory.rs:295-345`) caches built kits in `self.player` keyed by `(class.class, discipline.to_string(), level)`.

### Resource Pool and Cost Conversion Chain

1. `swtor_world::abilities::Ability::cost` (`crates/swtor_combat_data/src/abilities.rs:652-663`) checks `force_cost`, then `energy_cost`, then `action_point_cost` and returns the first positive value.
2. `swtor_world::combat::definition` (`crates/swtor_combat_data/src/combat.rs:805-832`) converts that cost into centi-units (`(amount * 100.0).round() as Centi`) on `AbilityDef.cost` and accumulates `meta.restore` and `meta.action_point_gain` into `AbilityDef.builds`.
3. `swtor_world::arsenal::CLASS_KITS` (`crates/swtor_combat_data/src/arsenal.rs:320-417`) assigns each of the 16 advanced classes one of three `Resource` variants (`Focus`, `Energy`, `Force`) and one of eight `Weapon` variants.
4. `openhero::armory::arm_player` (`crates/viewer_combat/src/armory.rs:3687-3700`) initializes `sim::Unit.resource` (`swtor_prep::combat::Pool`) and `out_of_combat_drain`. `Resource::Focus` allocates `Pool::new(0, 1_200, 0, now)` with `out_of_combat_drain = 40` (`sim::tuning::OUT_OF_COMBAT_FOCUS_DRAIN`). `Resource::Energy` allocates `armory.practice.energy_pool(now)` (`Pool::new(10_000, 10_000, 200, now).with_steps([(60, 500), (20, 300)])`) with `out_of_combat_drain = 0`. `Resource::Force` allocates `Pool::new(60_000, 60_000, 800, now)` with `out_of_combat_drain = 0`.
5. `sim::World::step` (`crates/sim/src/lib.rs:1090-1288`) advances `u.resource.advance(now)` per tick, drains `u.out_of_combat_drain` out of combat after `OUT_OF_COMBAT_DELAY_MS` (`5000` ms), gates activations in `check_ready` against `cost_of`, spends `cost` on execution, and grants `def.builds` on hit via `u.resource.gain`.
6. `openhero::hud_bridge::flash_feed` (`crates/openhero/src/hud_bridge.rs:116-120`, `235-241`, `462-468`) maps `Resource::Force` to HUD style `1.0`, `Resource::Energy` to `2.0`, and `Resource::Focus` to `3.0`, hardcodes all non-player targets to `2.0`, and populates `(energy_cost, force_cost, action_point_cost)` per slot based solely on `player_resource`. `openhero::flash::sync` (`crates/openhero/src/flash/sync.rs:134-137`) delivers those values to AS2 via `onChangedPlayerEnergyStyle` and `setCharacterResourceStyle`.

### Character Creation, Switching, and Reward Filtering Chain

1. `openhero::ccs` (`crates/openhero/src/ccs.rs:140-368`, `960-1146`) defines 8 `ORIGINS` and 16 `STYLES`, filters character creation combat styles via `styles_for` (all 8 Force styles for Force origins, all 8 Tech styles for Tech origins), and writes `.toon` files via `charselect::create_toon`.
2. `openhero::charselect` (`crates/openhero/src/charselect.rs:57-138`, `309-354`, `734-745`, `872-937`) maps 8 `CLASSES` (`jedi_knight`, `jedi_wizard`, `trooper`, `smuggler`, `sith_warrior`, `sith_sorcerer`, `spy`, `bounty_hunter`), saves both `class` (origin) and `kit: Option<(String, String)>` (combat style loadout and discipline) in `.toon`, and applies `kit_indices` on `play`.
3. `openhero::flash::discipline` (`crates/openhero/src/flash/discipline.rs:69-288`) populates `getsActiveDisciplineInfo`, `getsAvailableCombatStyles`, `getsDisciplineSelectionInfoByAdvancedClass:<id>`, and `getsPlayerLoadouts`, while `openhero::flash::panels_sync` (`crates/openhero/src/flash/panels_sync.rs:1234-1264`, `1522-1535`) pushes those values and `set_disciplines` from `panel_data::build_discipline_entries`.
4. `openhero::flash::commands` (`crates/openhero/src/flash/commands.rs:699-705`, `873-896`) switches disciplines in `cmdSelectDiscipline` and `cmdCommitDiscipline` using a 1-based index into `input::options::DISCIPLINES[loadout]`, and switches any of 8 classes or 48 disciplines from options via `openhero_loadout` and `openhero_discipline`.
5. `openhero::flash::mission_reward::RewardPlayer::context` (`crates/openhero/src/flash/mission_reward.rs:245-258`) builds a `PlayerContext` with `class_id` and `discipline_id` only, then filters rewards via `swtor_world::quest_rewards::RewardItem::is_for` and `swtor_world::conditions::evaluate_record`.

## Parity Inventory

The following components match SWTOR reference structure or behavior cleanly in OpenHero.

| Feature Area | SWTOR Rule | OpenHero Implementation | Source Citation |
| --- | --- | --- | --- |
| Full class roster schema loading | 8 base classes, 16 advanced classes, and 48 disciplines in `class.*` and `dis.*` | `ClassRoster::load` reads all 8 base classes, 16 advanced classes, and 48 disciplines dynamically from `.tor` GOM records and 10 `.stb` tables | `crates/swtor_combat_data/src/classes.rs:123-230`, `crates/swtor_combat_data/src/classes.rs:245-265` |
| Static discipline and style enumeration | 8 origin loadouts and 48 disciplines (3 per style) | `input::options::LOADOUTS` lists 8 classes, `input::options::DISCIPLINES` lists all 48 disciplines, and `CLASS_KITS` lists all 16 styles | `crates/input/src/options.rs:180-510`, `crates/swtor_combat_data/src/arsenal.rs:320-417` |
| Character creation Force vs Tech style gating | Force origins access all 8 Force styles and Tech origins access all 8 Tech styles | `ccs::styles_for` separates origins by `Origin.tech` and returns all 8 matching styles with own class first | `crates/openhero/src/ccs.rs:140-368` |
| Origin vs Combat Style `.toon` split | Origin story persists independently of combat style | `Toon` saves `class` (origin) separately from `kit: Option<(String, String)>` and `charselect::play` restores origin voice/ship separately from kit | `crates/openhero/src/charselect.rs:309-354`, `crates/openhero/src/charselect.rs:872-937` |
| Package layer merge precedence | Base, advanced base, and discipline `apc.*` packages layer with `AutoAcquire` priority | `player_kit` reads `[base, adv.base, disc]` and `loadout::merged` merges entries keeping marked duplicates first | `crates/swtor_combat_data/src/arsenal.rs:580-593`, `crates/swtor_combat_data/src/loadout.rs:227-247` |
| Focus and Rage pool bounds and OOC decay | Focus/Rage uses `0..12` pool starting at `0`, builds on attacks, and decays out of combat | `arm_player` creates `Pool::new(0, 1_200, 0, now)` with `OUT_OF_COMBAT_FOCUS_DRAIN = 40` (`0.4/s`) after `OUT_OF_COMBAT_DELAY_MS = 5000` | `crates/viewer_combat/src/armory.rs:3688-3690`, `crates/viewer_combat/src/armory.rs:3697-3700`, `crates/sim/src/tuning.rs:9-31` |
| Ability cost parsing and talent flat cost mods | Abilities read `ablForceCost`, `ablEnergyCost`, `action_point_cost` and `tal.*` `STAT` `68..=70` cost mods | `Ability::cost`, `combat::definition`, `auras::talent_aura`, and `sim::World::cost_of` apply `MetaStat::CostFlat` accurately | `crates/swtor_combat_data/src/abilities.rs:652-663`, `crates/swtor_combat_data/src/auras.rs:1416`, `crates/sim/src/lib.rs:1858-1867` |
| Weapon proficiency per combat style | Each of 16 styles uses its signature mainhand weapon class | `CLASS_KITS` maps single saber, dual sabers, double-bladed saber, blaster rifle, assault cannon, blaster pistol, dual pistols, and sniper rifle correctly | `crates/swtor_combat_data/src/arsenal.rs:295-417` |
| Proc-driven charge auras | Effects track charges via `ModifyCharges`, `ModifyAbilityCharges`, and `SetEffectProcs` | `auras::deeds_of`, `Aura::charges`, `AuraDef::procs`, and `sim::World::proc_glows` track reactive stack-based procs | `crates/swtor_combat_data/src/auras.rs:620-850`, `crates/sim/src/aura.rs:516-545`, `crates/sim/src/aura.rs:911-920` |
| Pyrotech `dis.*` record exception | Powertech Pyrotech uses `dis.powertech.firebug` in GOM | `conditions::discipline_record` translates `("powertech", "pyrotech")` to `"firebug"` | `crates/swtor_combat_data/src/conditions.rs:40-46` |
| Equipment slot count including Tactical | 7.x character gear has 15 slots including slot 15 (`Tactical`) | `gets_character::handle` and `hsl_enums` expose all 15 slots (`EQUIP_SLOT_EAR = 1` through `EQUIP_SLOT_TACTICAL = 15`) | `crates/flash_hud/src/ext/gets_character.rs:35-64`, `crates/flash_hud/src/hsl_enums.rs:72-86` |

## Divergence Inventory

The following behaviors run in OpenHero today with measurable deviations from SWTOR rules.

### Resource Pool Conflation and Wrong Constants

1. **All 16 combat styles collapse into 3 resource variants (`Resource::{Focus, Energy, Force}`).** OpenHero ignores the distinction between Focus and Rage, Force `100` and Force `600`, Smuggler/Agent Energy, Trooper 12 Energy Cells, and Bounty Hunter Heat in `crates/swtor_combat_data/src/arsenal.rs:170-183` and `crates/swtor_combat_data/src/arsenal.rs:320-417`.
2. **HUD `ENERGY_STYLE_*` codes are wrong for Focus, Energy, Cells, and Heat.** `hud_bridge::flash_feed` (`crates/openhero/src/hud_bridge.rs:116-120`) sends only `1.0` (`Force`), `2.0` (`Energy`), and `3.0` (`Focus`) instead of the AS2 specification `ENERGY_STYLE_FORCE` (`1`), `ENERGY_STYLE_FOCUS` (`2`), `ENERGY_STYLE_RAGE` (`3`), `ENERGY_STYLE_ENERGY` (`4`), `ENERGY_STYLE_HEAT` (`5`), `ENERGY_STYLE_AMMO_PLASMA` (`6`), `ENERGY_STYLE_AMMO_ION` (`7`), `ENERGY_STYLE_AMMO_AP` (`8`), and `ENERGY_STYLE_AMMO_NORMAL` (`9`). Focus characters therefore display the Rage/Focus wrong style index, Energy/Trooper/Bounty Hunter characters all display Focus (`2.0`) instead of `4.0`/`5.0`/`6.0..=9.0`, and NPC targets hardcode `2.0` (`crates/openhero/src/hud_bridge.rs:240`).
3. **Shadow and Assassin receive 600 Force instead of 100 Force.** `arm_player` (`crates/viewer_combat/src/armory.rs:3692-3694`) gives every `Resource::Force` style (`sage`, `sorcerer`, `shadow`, `assassin`) `60_000` centi-Force (`600` points) and `800` centi-Force/s (`8/s`) regeneration, whereas Shadow and Assassin use a `100` Force pool (`~10/s` `[UNVERIFIED]` regen). Meanwhile `swtor_prep::stats::Sheet::default` (`crates/swtor_prep/src/stats.rs:341`) defines `force_pool: 100.0` but never feeds `sim::Unit.resource`.
4. **Bounty Hunter Heat plays backwards as positive Energy.** Powertech and Mercenary use `Resource::Energy` (`100` down to `0`, regenerating upward) in `crates/swtor_combat_data/src/arsenal.rs:357-368` and `crates/viewer_combat/src/armory.rs:3691`, instead of starting at `0` Heat, adding cost toward `100`, and cooling down faster at `0..39` Heat than at `80..100` Heat.
5. **Trooper Energy Cells use Energy 100 scale instead of 12-cell display and cell styles.** Commando and Vanguard (`specialist`) are assigned `Resource::Energy` (`100` points, style `2.0`) rather than `12`-cell HUD scaling and `ENERGY_STYLE_AMMO_*` (`6.0..=9.0`) matched to active cell/discipline.
6. **Energy regeneration uses 3 tiers instead of 4 tiers and ignores Alacrity.** `Practice::default` (`crates/swtor_combat_data/src/arsenal.rs:51-63`) defines `energy_steps: [60, 20]` and `energy_rates: [5, 3, 2]` with `Pool::steps: [(i64, Centi); 2]` (`crates/swtor_prep/src/combat.rs:582`), omitting SWTOR's 4-tier breakdown (`>=60%`, `40%..59%`, `20%..39%`, `<20%`) matching `ENERGY_REGEN_FAST` through `ENERGY_REGEN_VERY_SLOW`. Furthermore, `Pool::advance` (`crates/swtor_prep/src/combat.rs:622-632`) never scales regeneration rate by `Unit.pace` (Alacrity).
7. **Quickbar cost slots follow `player_resource` instead of AS2 `abl*Cost` semantics.** `hud_bridge::flash_feed` (`crates/openhero/src/hud_bridge.rs:462-468`) routes `AbilityDef.cost` into `(energy_cost, force_cost, action_point_cost)` solely by `player_resource`, rather than preserving the underlying `ablForceCost`, `ablEnergyCost`, and `action_point_cost` distinction.

### Stances, Tank Threat, and Passive Kit Loading

1. **Tank stance threat (`2.5x`) is completely dead in live gameplay.** `sim::Unit.tank_stance` (`crates/sim/src/lib.rs:512`, `589`, `1587`) is initialized to `false` on spawn and is never set to `true` anywhere in `openhero` or `swtor_world`, leaving all 6 tank disciplines (`Defense`, `Immortal`, `Kinetic Combat`, `Darkness`, `Shield Specialist`, `Shield Tech`) at `1.0x` base threat instead of `250%`.
2. **All `_mods` and `.utility` ability packages are ignored.** `swtor_world::arsenal::player_kit` (`crates/swtor_combat_data/src/arsenal.rs:580-593`) reads only `apc.<class>.base`, `apc.<class>.<adv>.base`, and `apc.<class>.<adv>.<disc>`, never loading `apc.<class>.<adv>.utility` or any of the 48 `apc.<class>.<adv>.<disc>_mods` (`medicine_mods`) packages.
3. **`player_kit` evaluates `cnd.*` conditionals with an incomplete `PlayerContext`.** `crates/swtor_combat_data/src/arsenal.rs:634-639` populates only `discipline_id`, `level`, and `abilities`, leaving `class_id`, `advanced_class_id`, `faction`, `equipped_items`, and `inventory_items` empty when testing `COND_PASSES_CONDITIONAL`.
4. **Hardcoded static lists bypass `ClassRoster` across HUD and options.** `swtor_world::arsenal::CLASS_KITS`, `input::options::LOADOUTS`, `input::options::DISCIPLINES`, and `openhero::flash::panel_data::build_discipline_entries` (`crates/openhero/src/flash/panel_data.rs:16-30`) duplicate the roster statically instead of consuming `ClassRoster::load` (`crates/swtor_combat_data/src/classes.rs`).
5. **Shadow tank discipline is mislabeled as `Combat` in static options.** `input::options::DISCIPLINES` (`crates/input/src/options.rs:370-375`) labels Shadow's tank discipline as `"Combat"` (`name: "Combat"`, `key: "combat"`) instead of `"Kinetic Combat"`, colliding with Sentinel's `"Combat"` discipline display name.

### Combat Style Switching, HUD Filtering, and Armory Caching

1. **HUD Combat Styles tab restricts cross-faction styles and hides unselected styles.** `openhero::flash::discipline::styles_of` (`crates/openhero/src/flash/discipline.rs:87-108`) groups origins into 4 same-faction pairs (`["jedi_knight", "jedi_consular"]`, `["trooper", "smuggler"]`, `["sith_warrior", "sith_inquisitor"]`, `["bounty_hunter", "agent"]`), contradicting `ccs::styles_for` (`crates/openhero/src/ccs.rs:346-368`) and SWTOR 7.x cross-faction style rules. Worse, `discipline::combat_styles` (`crates/openhero/src/flash/discipline.rs:173-176`) filters out every style except `chosen.advanced` and always emits `SECOND_STYLE_UNMET = 2.0`.
2. **In-game `cmdCommitDiscipline` indexes the wrong discipline array and ignores `cmdCommitAdvancedClass`.** `crates/openhero/src/flash/commands.rs:699-705` indexes `input::options::DISCIPLINES[game.menu.gameplay.loadout]` (6 items spanning 2 styles, not 3 items of the clicked style) and `cmdCommitAdvancedClass` has no handler at all. Meanwhile `openhero_loadout` and `openhero_discipline` in the options menu (`crates/openhero/src/flash/commands.rs:873-896`) allow switching any character to all 8 base classes and 48 disciplines, bypassing Force versus Tech restrictions.
3. **Loadouts tab is read-only and single-slot hardcoded.** `discipline::loadouts_answer` (`crates/openhero/src/flash/discipline.rs:243-288`) hardcodes slot `1` as `VALID` (`1.0`), slots `2..=4` as `EMPTY_CREATE` (`4.0`), and slots `5..=10` as `LOCKED` (`3.0`), while `getsPlayerActiveLoadoutName` (`crates/flash_hud/src/bridge.rs:285`) always returns `"Loadout 1"`.
4. **`Armory::player` keys its kit cache on base `class.class` instead of `class.advanced`.** `crates/viewer_combat/src/armory.rs:302` uses `(class.class, discipline.to_string(), level)` rather than `(class.advanced, discipline.to_string(), level)`.
5. **`getsHasArmorProficiency` always returns `true`.** `crates/flash_hud/src/ext/gets_character.rs:98-100` unconditionally grants armor proficiency without checking `ClassRecord` or active Combat Style armor weight.
6. **Commando and Mercenary map to Medium armor instead of Heavy armor.** `armory::player_armor_weight` (`crates/viewer_combat/src/armory.rs:3574-3604`) assigns `"commando"` and `"mercenary"` to `ARMOR_MEDIUM` at `crates/viewer_combat/src/armory.rs:3600-3601` instead of `ARMOR_HEAVY_STANDARD`, undercutting their adaptive armor rating relative to SWTOR 7.x Heavy armor proficiency.

### Mission Rewards Role and Style Matching

1. **`RewardPlayer::context` drops `advanced_class_id`, `level`, `faction`, and `abilities`.** `crates/openhero/src/flash/mission_reward.rs:245-258` initializes `PlayerContext` with only `class_id` (`class.pc.<class>`) and `discipline_id`, leaving `advanced_class_id`, `faction`, `level`, `equipped_items`, `inventory_items`, `abilities`, and `achievements` as defaults (`None` / `0` / empty), so any mission reward condition (`cnd.*`) inspecting advanced class, level, or faction fails.
2. **Options `DISCIPLINES` mismatches AS2 `CombatStyles` naming for Sage (`force_wizard`) vs `dis.*` prefix lookups.** `discipline::record_key` (`crates/openhero/src/flash/discipline.rs:112-117`) maps `"sage"` to `"force_wizard"` for `class.pc.advanced.*`, while `combat_styles` (`crates/openhero/src/flash/discipline.rs:199`) queries `dis.{key}.` directly without consulting `ClassRecord` mirror/requirement links.

## Missing Features Inventory

The following SWTOR class, discipline, resource, and loadout features have no runtime implementation in OpenHero.

### Unimplemented Secondary Class Resource Bars and Sim Mechanics

1. **`swtor_prep::combat::Stacks` is unwired in `sim::Unit` and `hud_bridge`.** `crates/swtor_prep/src/combat.rs:651-668` exists only as a unit-tested helper (`centering_spends_only_when_full`) and is absent from `sim::Unit`, `sim::World`, and `flash::Feed`.
2. **Ability cost and availability gating on secondary resource stacks is missing.** Stack-spending abilities do not consume or gate against dedicated secondary resource bars in `sim::World::check_ready`. Those abilities include Sentinel `Zen` and Marauder `Berserk` (`30` `Centering` or `Fury`), Scoundrel `Sucker Punch` and Operative `Laceration` (`Upper Hand` or `Tactical Advantage`), Commando `Supercharged Cell` and Mercenary `Supercharged Gas` (`10` `Supercharge` stacks), and Vanguard `Cell Burst` and Powertech `Energy Burst` (`Energy Lodes`).
3. **Secondary HUD resource trackers are absent.** AS2 class-resource indicators and stack counters beyond the single `resource` / `max_resource` bar are not pushed to Flash.

### Unimplemented Ability Tree, Utilities, and Talent Stat IDs

1. **GOM schema decoding omits 13 class and ability-tree fields.** `fmt_swtor::gom::known::ClassRecord` (`crates/fmt_swtor/src/gom/known.rs:3238-3285`) omits `chrAdvancedClassMirrorAdvancedClassId`, `chrAdvancedClassRequirementStoryClassId`, `chrAdvancedClassRequirementLegacyUnlock`, and `chrAdvancedClassDataClassImage`. `DisciplineRecord` (`crates/fmt_swtor/src/gom/known.rs:3289-3318`) omits `disDisciplineUtilityPackageId`, `disDisciplineUnlockLevelToListOfUtilityChoices` (the 8 choice tiers at levels `23`, `27`, `39`, `43`, `51`, `64`, `68`, `73`), `disDisciplineUtilityBitToUnlockedAsset`, `disDisciplineUnlockedAssetToUtilityBit`, `disDisciplineUtilityBitToUnlockLevel`, `disDisciplineUnlockLevelToDefaultUtilityBit`, `disDisciplineUpgradedAbilities`, `disDisciplineOffRole`, and `disDisciplineRoleDetailsId`.
2. **Ability Tree selection state and AS2 handlers are unimplemented.** `crates/flash_hud/src/ext/gets_general.rs:78-82` falls back to default stubs for `getsDisciplineAbandonCost`, `getsDisciplineModifyStatus`, and `getsDisciplineWindowInfo`, and `crates/flash_hud/src/ext/gets_general.rs:403-457` falls back to default stubs for `getsDisciplineChoices`, `getsDisciplineProgressionTreeInfo`, `getsDisciplineTreeLevels`, `getsDisciplineUtilityInfo`, and `getsPlayerLoadoutDisciplineUtilities`. `crates/openhero/src/flash/commands.rs` does not handle `cmdsSetDisciplineChoice`, `cmdCommitDisciplineUtilities`, `cmdResetDisciplineUtilities`, `cmdSendDisciplineUtilityInfo`, `cmdRequestAbandonDiscipline`, or `cmdRequestAbandonDisciplineInTheField`.
3. **Unmapped `tal.*` `STAT_*` modifiers are silently dropped.** Any talent modifier outside the 22 IDs in `swtor_world::auras::talent_aura` (`crates/swtor_combat_data/src/auras.rs:1414-1437`) is recorded as `"STAT {other} {amount} not played"` and never modifies resource regeneration, armor penetration, damage reduction, pushback resistance, or ability upgrades.

### Unimplemented Combat Style Unlocking, Switching, and Loadout Persistence

1. **Second Combat Style unlocking and selection is missing.** Subscribers' second Combat Style slot, Force alignment legacy prerequisite (`chrAdvancedClassRequirementLegacyUnlock`), and live switching via `cmdCommitAdvancedClass`, `cmdToggleCombatStylesIconsWindow`, and `cmdRequestUpdateCombatStylesIcons` are unimplemented.
2. **Loadout management commands and persistence are missing.** `cmdCreateNewLoadout`, `cmdCreatePlayerLoadout`, `cmdCopyActivePlayerLoadout`, `cmdLoadLoadout`, `cmdLoadPlayerLoadout`, `cmdSetPlayerLoadoutName`, `cmdSetReadyLoadout`, `cmdRequestRemoveReadyLoadout`, `cmdRequestSwapReadyLoadout`, and `getsPlayerActiveLoadout` are unhandled, and `.toon` files persist only one active `(class, discipline)` tuple rather than multi-slot loadouts (style, discipline, utility bitmask, quickbars, gear, and outfit).

## Open Uncertainties

1. **Unmounted live `.tor` archive verification `[UNVERIFIED - Archive]`.** Because `/run/media/system/SSD2/` is unmounted during this audit, exact per-record `dis.*` role enum mappings (`2` / `3` / `4`), `chrClassContainerSpecMap` mappings, `chrAdvancedClassRequirementLegacyUnlock` values, and all `tal.*` unplayed `STAT_*` IDs across the 48 `_mods` packages could not be queried directly against the live game files.
2. **Authoritative server-side resource regeneration constants `[UNVERIFIED - Server]`.** Exact baseline Sage/Sorcerer versus Shadow/Assassin Force per-second regeneration rates (`8/s` vs `10/s`), the bottom `<20%` Energy/Cells regeneration rate (`ENERGY_REGEN_VERY_SLOW`, `1/s` vs `2/s`), the top `>=80` Heat dissipation rate, exact Alacrity resource-regen tick scaling formulas, and Focus/Rage out-of-combat grace delay and decay rate reside server-side and cannot be derived from client GOM records alone.
3. **Server-side tank stance threat multiplier and discipline passive gating `[UNVERIFIED - Archive + Server]`.** Phase 1 GOM data confirms all six tank stances add `+2.0` to `stat 81` (`3.0x` threat / `+200%`), resolving the base tank stance threat multiplier `[VERIFIED - Phase 1 GOM]`; ability-specific modifiers and which secondary stack abilities validate stacks via server-only ability checks versus client `cnd.*` records remain `[UNVERIFIED - Archive + Server]`.
4. **Live AS2 Discipline and Loadouts SWF argument shapes `[UNVERIFIED - Archive]`.** Exact array/object layouts expected by `AbilityTreeView` (`getsDisciplineProgressionTreeInfo`, `cmdsSetDisciplineChoice`, `cmdCommitDisciplineUtilities`) and `LoadoutsListPanel` (`cmdLoadPlayerLoadout`, `cmdCreatePlayerLoadout`) were not re-verified against disassembled ActionScript functions in `hud_dump/*.dis` during this milestone.
