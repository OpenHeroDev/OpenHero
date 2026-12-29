# How the game represents companions

This document records everything the client's own data says about companion characters. It covers the records, the fields, the tables that tie them together and the interface names that read them.

Nothing is copied from the game. Every record name and field id below was read from a retail install with `tor gom`, and every count was measured on the 2026-12 install. Facts that come from the third-party server emulator are labelled, because the client cannot confirm them.

The plan for the companion work, and what is built from it, is in [`COMPANION-IMPLEMENTATION-PLAN.md`](COMPANION-IMPLEMENTATION-PLAN.md).

## 1. The shape of a companion

A companion is not one record. It is five records that name each other.

| layer | record | what it holds |
| --- | --- | --- |
| The body | `npc.*` | A normal NPC template: model, appearance, level, movement and fight packages, and its abilities. |
| The contact | `nco.*` | The entry in the player's contact list: portrait, category, influence cap, map note and the NPC it points at. |
| The roster row | `chrCompanionInfo_Prototype` | Per-companion gameplay data: gender, gift tastes, romance, gear container, tank, damage and heal kits. |
| The class list | `chrCompanionTable_Prototype` | Which companions belong to which origin class, and the mission that tracks their recruitment. |
| The outfit | `ipp.companion.*` | The dressed base look the companion wears before the player changes its gear. |

A companion that the game puts on the map in a story scene is still an ordinary NPC record. Everything that makes it a companion lives in the four records beside it.

This is why a companion can be placed, dressed, animated, voiced and made to fight with the code the engine already has for NPCs.

## 2. Counts on the 2026-12 install

| what | count | how it was counted |
| --- | --- | --- |
| `npc.companion.*` records | 290 | `tor gom npc.companion. --all` |
| `nco.*` records | 187 | field census, kind `nco` |
| `apn.companion.*` ability packages | 99 | `tor gom apn.companion. --all` |
| `ipp.companion.*` outfits | 403 | `tor gom ipp.companion. --all` |
| Rows in `chrCompanionInfo_Prototype` | 189 | `chrCompanionInfoData`, a map of 189 entries |
| Rows in `chrCompanionTable_Prototype` | 8 | `chrCompanionTableRowData`, a map of 8 entries |

The three counts differ on purpose. The 290 NPC records include variants that are not separate companions, such as a `_combat` copy of a story version. The 189 info rows include companions from later expansions that no origin class list names. The 8 class rows are the original eight origin classes.

The reader measures the roster from those two tables on the same install. It holds 189 companion rows. Every row names an NPC record, and 176 rows also name a contact record. The class table lists 48 of the 189 rows and leaves 141 rows with no origin class. Forty-two of the listed companions belong to one class, and six belong to four classes. The six are C2-N2, 2V-R8, HK-51 and the ewok Treek, and HK-51 and Treek hold one record per faction.

Companion contact records come in naming groups, and the group says which expansion added the companion. The groups seen so far are `nco.companions_original.*`, `nco.companions_updated.*` and `nco.companions_kotfe.*`.

## 3. The contact record (`nco.*`)

A contact record is the player-facing half of a companion: where its portrait and name come from, what kind of entry it is, and how far its influence can go.

| field id | name | type | objects | what it holds |
| --- | --- | --- | ---: | --- |
| `4000004e03059eef` | `cntNpcSpec` | ref | 176 | The `npc.` record this contact is. |
| `4000004e03059ee9` | `cntImage` | string | 184 | The portrait image path, for example `companions/fe/satele_shan`. |
| `4000004e1a616338` | `cntContactCategory` | int | 185 | The contact list section the entry appears under. 16 distinct values. |
| `4000004e1a616339` | `cntFollowerCategory` | int | 185 | The follower filter the entry appears under. 18 distinct values. |
| `4000004e0306fe78` | `cntMaximumInfluence` | int | 186 | The highest influence the companion accepts. |
| `4000004e287b01b8` | `cntMaximumInfluenceLevel` | int | 187 | The highest influence rank the companion reaches. |
| `4000004ea60315ab` | `cntInteractions_2` | list | 123 | The actions the contact offers, one entry per interaction. |
| `4000004ea60315a9` | `cntInteractionConditionId` | ref | 123 | A condition that must hold for one interaction. 398 uses. |
| `4000004ea60315aa` | `cntInteractionStringId` | ref | 123 | The label for one interaction, as a string reference. 398 uses. |
| `4000004e03059eed` | `cntTraits` | map | 2 | Two records use it, both test records. |
| `4000004e03059eea` | `cntRewards` | map | 1 | One test record. |
| `4000003d3c0c16330` | `cntReactivationConditionalId` | ref | 55 | A condition for a contact that can be regained after being lost. |
| `4000004294dce533` | `cntConditionId` | ref | 48 | A condition for the contact's map note. |
| `4000004294dce532` | `cntAreaId` | ref | 48 | The area the map note sits in. |
| `4000004294dce531` | `cntMapNoteId` | ref | 48 | The map note the contact shows. |
| `4000004294dce534` | `cntLocations` | list | 37 | Where the contact can be found. |
| `40000042a063cae3` | `cntAlerts` | list | 21 | Alerts the contact can raise. One record holds 24. |
| `40000042a8f0aa70` | `cntAlertOwnerId` | ref | 22 | The contact that owns an alert. |
| `40000042a063cae4` | `cntQuestId` | ref | 22 | A mission the contact is tied to. |

The influence caps are shared, not per-companion numbers. The observed set is 250,000, 62,500 and 10,000, and the matching rank caps are 50, 25 and 10. A base-game companion uses the first pair and a later-expansion companion uses a smaller one.

`cntContactCategory` and `cntFollowerCategory` hold ids of about 3.6 quadrillion, which is the range the game uses for its own category objects. The 16 and 18 values seen have not been named yet.

## 4. The roster row (each entry in `chrCompanionInfo_Prototype`)

The prototype holds one map, `chrCompanionInfoData` (`4000000a4e63e822`), of 189 rows. Each key is a companion spec id and each value is that companion's row.

A row is the gameplay half of a companion. It says how the companion likes to be treated, what it can wear, and what it does in a fight.

| field id | name | rows | what it holds |
| --- | --- | ---: | --- |
| `4000000794276e0f` | `_Minimum_Affection` | 189 | The lowest affection value. Every row holds −1000. |
| `4000000794276e10` | `_Maximum_Affection` | 189 | The highest affection value. Every row holds 10000. |
| `4000000794276e0e` | `_Starting_Affection` | 1 | One row holds 10000. |
| `4000000ddd1e5927` | `_AffectionMultiplier` | 189 | A multiplier on affection gains. Every row holds 1. |
| `4000000794276e12` | `_Threshold_List` | 189 | Influence thresholds. Every row holds an empty list. |
| `4000000794276e13` | `_Romance_List` | 189 | Romance stages. Every row holds an empty list. |
| `40000008257639b5` | `_Profession_Modifiers` | 189 | Crew skill modifiers. Every row holds an empty map. |
| `4000000849010a7f` | `_Gift_Interest_Unromanced_Map` | 189 | 12 entries: gift type to how much the companion likes it. |
| `4000000849010a80` | `_Gift_Interest_Romanced_Map` | 7 | The same for a romanced companion. 0, 1 or 3 entries. |
| `4000000817a0a8b8` | `_Number` | 48 | A small number, 1 to 9. |
| `4000000a2d7b8784` | `_Equipment_Container` | 189 | The container the companion's gear goes in. 15 distinct containers. |
| `4000000c5b206ddf` | `_Portrait` | 178 | The interface portrait, as `img://gfx/portraits/...`. |
| `40000010dae90947` | `_Gender_Male` | 135 | True when the companion is male. |
| `400000331eb88878` | `_Appearance_Class` | 184 | The origin class whose look and story the companion shares. |
| `400000429d749a30` | `_WeaponSpec` | 189 | The weapon the companion holds. |
| `4000004e074bfb28` | `_TankSpec` | 180 | The tank kit. 47 distinct kits. |
| `4000004e074bfb29` | `_DpsSpec` | 180 | The damage kit. 46 distinct kits. |
| `4000004e074bfb2a` | `_HealSpec` | 179 | The heal kit. 45 distinct kits. |
| `4000004273335770` | `TankStatPkg` | 180 | One stat package, shared by all 180. |
| `4000004273335771` | `DpsStatPkg` | 180 | One stat package, shared by all 180. |
| `4000004273335772` | `HealStatPkg` | 180 | One stat package, shared by all 180. |
| `40000042a56bf082` | `CanSellJunk` | 186 | The companion can sell junk items. |
| `4000004e2729c998` | `CanCraft` | 149 | The companion can craft. |
| `400003d27e56c860` | `BlockGearReclaim` | 31 | The companion's gear cannot be reclaimed. |
| `40000042d2116201` | `ConvertsLegacyAffection` | 74 | The companion's old affection converts to the new influence. |
| `40000042a56bf083` | `ExcludeFromCinematics` | 32 | The companion stays out of cutscenes, as the ship droids do. |
| `400000420e6fbf93` | `DecorationId` | 153 | The stronghold decoration that places this companion. |
| `400000420e6fbf94` | `FallbackDecorationId` | 153 | The decoration used when the first is not owned. |
| `4000004e6eb9f288` | `DecorationGrantOverrideConditionalId` | 5 | A condition that changes which decoration is granted. |

The three kit fields and the three stat package fields answer a question this repository previously assumed was server-side only. The client does name a per-companion tank kit, damage kit and heal kit, and it names a stat package for each role.

Two facts about those fields are measured but not explained. The damage and heal stat packages are the same reference on the row that was dumped (`0c110bf7d7500853`), while the tank package is a different one (`7574066a18e88a66`). And the kit references are drawn from 47, 46 and 45 distinct values, so the kits are shared across companions rather than authored per companion.

The row also carries the name tables that tie spec ids to names.

| field id | name | entries | what it holds |
| --- | --- | ---: | --- |
| `4000000b6e5bb1b8` | `chrCompanionSpecToSimpleNameIdentifier` | 189 | Spec id to a short name id. |
| `4000000b72f732d7` | `chrCompanionSimpleNameIdentifierToString` | 141 | Short name id to text. |
| `4000000b8c279056` | `chrCompanionTableNameList` | 8 | Class table only: the names, one per companion. |
| `4000004e4a9fd9f8` | `chrCompanionNameSIdToSpecs` | 141 | Name id back to spec ids. |
| `40000042652ad019` | `chrCompanionSimpleNameToNumber` | 109 | Name to the companion's small number. |
| `40000042652ad01a` | `chrCompanionSpecToNumber` | 157 | Spec to the companion's small number. |

Every one of the 189 rows has a short name id, and 141 texts cover them, so 48 rows share a text with another row. The texts are short keys such as `ashara`, `rusk` and `guss`, not the names a player reads.

The on-screen name is not in these tables. It comes from the string reference on the companion's own NPC record, and 188 of the 189 rows resolve one.

The string reference names its table as `str.npc`, and the file for that table is `<lang>/str/npc.stb`. A reader that passes the printed name straight into the file path looks in `str/str/npc.stb`, finds nothing, and reports no name for almost every record. That is why the earlier reader named 1 record out of 290.

## 5. Class ownership (`chrCompanionTable_Prototype`)

This prototype holds `chrCompanionTableRowData` (`40000010520a476a`), a map of 8 rows. Each key is an origin class and each value is that class's companion list.

All eight keys have been read. They are `class.pc.jedi_knight`, `class.pc.jedi_wizard`, `class.pc.trooper`, `class.pc.smuggler`, `class.pc.sith_warrior`, `class.pc.sith_sorcerer`, `class.pc.bounty_hunter` and `class.pc.spy`, and `spy` is the Imperial Agent.

A row holds:

| field id | name | what it holds |
| --- | --- | --- |
| `400000078f6eef53` | `chrCompanionTableSpecList` | The class's companions, as spec ids. |
| `4000000b8c279056` | `chrCompanionTableNameList` | The same companions as text names. |
| `400000078f6eef54` | `chrCompanionTableCompanionQuest` | The mission that tracks recruiting them. |
| `40000034b21f4101` | `chrCompanionTableTrackerCompanion` | The companion the tracker counts. |
| `40000034b21f4102` | `chrCompanionTableTrackerFaction` | The faction the tracker counts for. |
| `40000034b21f4103` | `chrCompanionTableTrackerGlobal` | The shared tracker record. |
| `40000041966c0620` | `chrCompanionToClasses` | A map of 48 entries from companion to classes. |

The eight rows hold 66 entries over 48 distinct companions. The Sith Warrior row and the Imperial Agent row hold nine entries each, and the other six rows hold eight. Eighteen entries are repeats, because the six companions above are listed once in each class of their faction.

The tracking missions are named `qst.companion.imperial.sith_warrior.companion_tracker.*` and `qst.companion.republic.smuggler.companion_tracker.*`, so the tracker exists once per faction and class.

This table is the correct source for the class roster. The naming convention `npc.companion.<class>.<name>` agrees with it in the records that were checked, but the table is authored data and the name is a convention.

## 6. Supporting tables

| record | field | entries | what it holds |
| --- | --- | ---: | --- |
| `chrCompanionAffectionRankMap_Prototype` | `chrCompanionAffectionValueToRankMap` (`40000008623c15ef`) | 9 | Affection value ranges to influence rank. |
| `chrCompanionSpecMap_Prototype` | `chrCompanionSpecMap` (`4000003337893e4e`) | 29 | A map from spec id to a spec kind. |
| `contactsPrototype` | `cntContactsById` (`4000004e18da26f8`) | 187 | Every contact, by id. |
| `contactsPrototype` | `cntNpcSpecToContactMap` (`4000004e0309bd99`) | 176 | NPC record to its contact. |
| `contactsPrototype` | `cntContactToNpcSpecMap` (`400000427ad561d0`) | 176 | Contact to its NPC record. |
| `contactsPrototype` | `cntContactAltCompanion` (`40000042bc284080`) | 1 | A contact whose companion is a stand-in for another. |
| `contactsPrototype` | `cntGrantedQuestIdToContactAlerts` (`40000042bee871f0`) | 67 | Missions whose reward is a contact alert. |

The two 176-entry maps are the join an engine wants. Given an NPC record, `cntNpcSpecToContactMap` finds the contact, and the contact holds everything else.

The counts differ because 187 contacts exist, 176 of them name an NPC, and some NPCs are named by more than one contact.

## 7. What the NPC record says about a companion

A companion's `npc.` record is an ordinary template with companion-specific package values. One dumped example is the Jedi Knight companion Kira Carsen.

| field | value on that record |
| --- | --- |
| `npcMovementPackage` | `pkg.movement.companion` |
| `npcCoverPackage` | `pkg.cover.companion` |
| `npcAggroPackage` | `pkg.aggro.custom.extreme` |
| `npcWanderPackage` | `pkg.wander.npc.none` |
| `npcAbilityPackages` | `apn.companion.kira_carsen` |
| `npcCharBibleEntry` | `chr.kira_carsen` |
| `npcMinLevel` / `npcMaxLevel` | 1 and 1 on the story record, 50 on its `_combat` copy |

A companion therefore brings its own movement package, its own cover package and its own ability package. The `_combat` copy exists so the companion can appear at a fight-appropriate level without changing the story record.

### The package strings name nothing the client holds

The movement and cover packages are labels rather than records. The census finds 4 movement values across 54,313 NPCs and 3 cover values, so every companion shares one movement label and one cover label.

| field | values |
| --- | --- |
| `npcMovementPackage` | `pkg.movement.npc.regular`, `pkg.movement.companion`, `pkg.movement.npc.slow`, and a fourth value not seen |
| `npcCoverPackage` | `pkg.cover.npc.regular`, `pkg.cover.none`, `pkg.cover.companion` |

Three checks show that nothing in the client consumes the label.

- No game object begins `pkg.movement` or `pkg.cover`. The 33 `pkg.*` objects are space-combat and profession-trainer packages, and none of them is a movement or cover package.
- Neither client executable contains the text `pkg.` at all, in ASCII or in UTF-16. The client cannot be resolving these names to code of its own.
- A record that did resolve would carry numbers. These labels carry none.

This is an inference, stated as one: the label is authored for the server, travels in the client's copy of the NPC template, and the client draws nothing from it. That reading matches the emulator, which had to measure aggro radii in retail play because no file holds them. **Emulator only** for the server side.

The result for an engine is that follow distance and cover behaviour cannot be read from the client data. They must be chosen, or measured in retail.

Two flags outside the NPC record mark companion behaviour. `npcIsTemporaryCompanion` (`40000042bd8893d0`) is true on 222 records, which are the companions a mission lends the player for one scene. `hydTriggerInstigatedByCompanion` (`40000002bb835990`) is true on 686 Hydra records, and it lets a script check that a companion caused the event.

## 8. Script conditions that read companion state

Authored scripts ask about companions through conditions, so any engine that runs those scripts has to answer them.

| condition field | objects | what it asks |
| --- | ---: | --- |
| `cndContactStatusStatuses` (`4000004e2b65777b`) | 20,132 | Is the contact at one of these statuses? |
| `cndHasContactId` (`40000042b7433340`) | 68 | Does the player have this contact? |
| `cndSummonedCompanionId` (`4000004e2b657779`) | 159 | Is this companion the one currently out? |
| `cndInfluenceContactId` (`4000004e0c0f288d`) | 176 | The contact whose influence is being compared. |
| `cndInfluenceValue` (`4000004e0c0f288e`) | 170 | The influence number to compare against. |
| `cndInfluenceComparison` (`4000004e0c0f288f`) | 174 | The comparison, as one of five operators. |
| `cndInfluenceCompareContactId` (`40000042b75b0101`) | 4 | Compare one companion's influence with another's. |

The condition set is the closest thing to a written specification of what the game tracks. It distinguishes a contact the player has from a companion that is currently summoned, and it compares influence by value, by rank threshold and between two companions.

A lost companion is regained only when its `cntReactivationConditionalId` holds (`regain_lost` in `crates/openhero/src/flash/companion_ui.rs`). The check is strict (`evaluate_known_by_id` in `crates/swtor_combat_data/src/conditions.rs`): if any part of the condition cannot be worked out, the companion stays lost and the log says which part. Contact statuses, Force alignment, achievements and known abilities count as not worked out here.

## 9. Hydra commands and conversation effects

Authored Hydra scripts name three companion commands. `Summon Companion` brings a companion out, `Grant Companion` adds one to the roster, and `dismiss_companion` sends one away. The scripts also use `On Custom:Companion Quest Check` as a trigger, which appears 20 times.

Conversations change influence directly. `cnvTransactionInfluenceChanges` (`400000429a7ba581`) is a map on 10,537 conversation records, and it holds the affection change a line or a mission completion awards.

The gift system is a separate loop. A gift item names the gift type, the companion's row gives that type's interest, and the result moves the affection value that the rank map turns into a rank.

Using a gift from the bag gives it to the companion that is out (`crates/swtor_story/src/gifts.rs` and `crates/openhero/src/flash/gifts.rs`). The gain is these multiplied together, rounded, and held to the companion's `cntMaximumInfluence`:

| Factor | Table | Looked up by |
| --- | --- | --- |
| Points | `itmGiftMultiplierQuality` | The gift's quality. |
| Liking | `itmGiftMultiplierCategoryInterest` | The companion's interest in the gift's `itmGiftType`. |
| Rank | `itmGiftMultiplierDeltaRank` | The gift's `itmGiftAffectionRank` less the bracket its influence is in. |

The cast time is the item's use ability's. Moving, being hurt, a fight or losing the companion breaks it off and keeps the gift. A gift that would earn nothing is refused and kept.

Not done yet: whether the character romanced the companion is not tracked, so the romanced interests are never used. The giver's bonus to gift influence, the companion's spoken reaction, the giving animation, and the tooltip's line on how much the companion likes the gift are missing too.

## 10. Interface names

The Flash interface already has names for every companion action, which tells us what the shipped interface expects from the game.

| name | where | what it does |
| --- | --- | --- |
| `cmdSummonCompanion` | command table | Summons the active companion. |
| `cmdSelectCompanionRole` | command table | Opens the role picker. |
| `cmdSetCompanionRole` | command table | Sets the role. |
| `cmdToggleCompanionQuickbar` | command table | Shows the companion's ability bar. |
| `cmdCompanionQuickslotPressed` | command table | A slot on that bar was pressed. The first argument is read as the slot, from 1. |
| `cmdToggleAutoCast` | command table | Switches an ability on or off. The name is all that is known; see below. |
| `getsCompanionInfluence` | get table | The companion's influence value. |
| `getsIsCompanionActive` | get table | Whether the companion is out. |
| `setCompanionRole` | set table | Sets the role from a script. |
| `setCompanionSummonable` | set table | Enables or disables summoning. |
| `onChangedCompanionInfluence` | event | Fires when influence changes. |
| `getsCompanionDamageStat` | get table | The damage stat row. |
| `getsCompanionSurvivabilityStat` | get table | The survivability stat row. |
| `getsCompanionSupportStat` | get table | The support stat row. |

`docs/HUD.md` records the party frame's `mc_companion` element and the `CompanionBar` profile element. The tutorial enum has a companion entry at 30, so the game teaches the player about companions during the first companion mission.

The three stat getters return a label and a number, which is the pair the interface prints beside the role icon.

### Switching abilities on and off

Every ability starts switched on. `cmdToggleAutoCast` switches the companion's ability on or off for the role it is in. A companion never uses a switched-off ability by itself, taunts and heals included (`crates/sim/src/companion_ai.rs`). Pressing its slot uses it whether it is on or off, and in any stance.

- **Aim.** A heal or other friendly ability goes to the friend the player has targeted, or else to the player. Any other goes to the player's enemy, or else to the one the companion is fighting.
- **Timing.** A press waits up to 3 seconds for the companion's cast or global cooldown to end. If the ability can't be used then, the player is told why.
- **Saving.** The choices are kept for each companion and role in the character's mission save, in lines of their own: `companion_off <companion> <role> <abilities>`. A save with nothing switched off has no such line, so older saves load as they are.

None of this has been checked in SWTOR. The open points are:

- **The command.** `cmdToggleAutoCast` is taken from the client's command table by its name, and its arguments are not known. OpenHero accepts any argument that names one of the companion's abilities, and logs the arguments when none does.
- **The light.** The bar's `isAutoCastOn` argument is taken to be what shows the green light.
- **The start.** Which abilities start switched off is not known. `ablAbilityDataAutoCastActiveByDefault` is true on 162 package records and may hold the answer.

## 11. What the client does not contain

The client data describes companions completely. The client executable adds no separate companion system on top of it.

- Searching both client executables for companion, affection, alliance and summon terms finds only two matches, and both are enum values rather than code: a region type for a companion-private area, and a container spec for companion equipment.
- The follow logic, the summon and dismiss handlers, the influence arithmetic and the server's answer to each script condition are absent. They lived on the server.
- Nothing in the executables names a companion AI state.

The emulator's model agrees. It keeps companions in a world-level contact list with add, set-status, summon, summon-active, dismiss and delete operations, and it answers the script conditions from that list. **Emulator only.**

The practical conclusion is that the client tells an engine what a companion is and what it can do, and the engine must supply when it follows, when it fights and how it is summoned.

## 12. Companion combat kits

The three kit fields do not point at ability records. Each one points at an ability package named for a weapon family and a role.

| field | package it names on the dumped row |
| --- | --- |
| `_TankSpec` | `apc.companion.weapon_set.sniper_rifle.tank` |
| `_DpsSpec` | `apc.companion.weapon_set.sniper_rifle.dps` |
| `_HealSpec` | `apc.companion.weapon_set.sniper_rifle.healer` |

The naming explains the counts in section 4. There is one kit per weapon family per role, not one per companion, so 180 rows share 47, 46 and 45 distinct kits.

The install holds 47 kits across 16 weapon families. Fifteen families have all three roles, and `lokin_rakghoul` has only a damage kit and a tank kit.

| family | roles |
| --- | --- |
| `assault_cannon` | damage, healer, tank |
| `atst` | damage, healer, tank, as `basilisk_dps`, `basilisk_healer` and `basilisk_tank` |
| `blaster` | damage, healer, tank |
| `dual_blaster` | damage, healer, tank |
| `dual_wield_lightsaber` | damage, healer, tank |
| `dual_wield_lightsaber_dark` | damage, healer, tank |
| `dualsaber` | damage, healer, tank |
| `dualsaber_dark` | damage, healer, tank |
| `lightsaber` | damage, healer, tank |
| `lightsaber_dark` | damage, healer, tank |
| `lokin_rakghoul` | damage, tank |
| `non_human_droid` | damage, healer, tank |
| `sniper_rifle` | damage, healer, tank |
| `techblade` | damage, healer, tank |
| `techblade_dark` | damage, healer, tank, with the healer role named `heal` |
| `techstaff` | damage, healer, tank |

The row's `_TankSpec`, `_DpsSpec` and `_HealSpec` name the kit for each role directly, and OpenHero uses those (`resolve_kit_for_install` in `crates/swtor_story/src/companions.rs`). `_WeaponSpec` does not choose the kit: a check on 2026-12-21 found only four different values in it, and none of them names a record in the install.

### Every kit's abilities

The table lists each kit's abilities in the package's order with the `abl.companion.` or `abl.` prefix dropped. The install spells the damage role `dps` and the heal role `healer`. A name that begins `weapon_set.` is the kit's own ability. A name that begins `player.` or `trait.` is a shared one.

| kit | role | abilities |
| --- | --- | --- |
| `assault_cannon` | dps | `assault_cannon.dps.aoe_attack`, `assault_cannon.dps.execution_attack`, `assault_cannon.dps.single_stun`, `assault_cannon.dps.single_target_attack`, `assault_cannon.dps.single_target_dot`, `buff_controller_new`, `proficiency.weapon.assault_cannon` |
| `assault_cannon` | healer | `assault_cannon.healer.channel_heal`, `assault_cannon.healer.kolto_shell`, `assault_cannon.healer.single_target_heal`, `assault_cannon.healer.single_target_hot`, `assault_cannon.healer.single_target_mez`, `buff_controller_new`, `proficiency.weapon.assault_cannon`, `trait.healer.ardent_protector.blaster`, `trait.healer.ardent_protector.passive`, `trait.healer.healers_mark`, `trait.healer.threat_reduction` |
| `assault_cannon` | tank | `assault_cannon.tank.aoe_attack`, `assault_cannon.tank.aoe_pull_mk2`, `assault_cannon.tank.aoe_taunt`, `assault_cannon.tank.single_target_attack`, `assault_cannon.tank.single_target_taunt`, `buff_controller_new`, `proficiency.armor.shield`, `proficiency.weapon.assault_cannon`, `tank_threat_booster` |
| `atst` | basilisk_dps | `atst.dps.basilisk_aoe_attack`, `atst.dps.basilisk_execution_attack`, `atst.dps.basilisk_single_stun`, `atst.dps.basilisk_single_target_attack`, `atst.dps.basilisk_single_target_dot`, `buff_controller_new`, `proficiency.weapon.rifle` |
| `atst` | basilisk_healer | `atst.healer.basilisk_channel_heal`, `atst.healer.basilisk_kolto_shell`, `atst.healer.basilisk_single_target_heal`, `atst.healer.basilisk_single_target_hot`, `atst.healer.basilisk_single_target_mez`, `buff_controller_new`, `proficiency.weapon.rifle`, `trait.healer.ardent_protector.beast`, `trait.healer.ardent_protector.passive`, `trait.healer.healers_mark`, `trait.healer.threat_reduction` |
| `atst` | basilisk_tank | `atst.tank.basilisk_aoe_attack`, `atst.tank.basilisk_aoe_pull`, `atst.tank.basilisk_aoe_taunt`, `atst.tank.basilisk_single_target_attack`, `atst.tank.basilisk_single_target_taunt`, `buff_controller_new`, `proficiency.armor.shield`, `proficiency.weapon.rifle`, `tank_threat_booster` |
| `blaster` | dps | `blaster.dps.aoe_attack`, `blaster.dps.execution_attack`, `blaster.dps.single_stun`, `blaster.dps.single_target_attack`, `blaster.dps.single_target_dot`, `buff_controller_new`, `proficiency.weapon.pistol` |
| `blaster` | healer | `blaster.healer.channel_heal`, `blaster.healer.kolto_shell`, `blaster.healer.single_target_heal`, `blaster.healer.single_target_hot`, `blaster.healer.single_target_mez`, `buff_controller_new`, `proficiency.weapon.pistol`, `trait.healer.ardent_protector.blaster`, `trait.healer.ardent_protector.passive`, `trait.healer.healers_mark`, `trait.healer.threat_reduction` |
| `blaster` | tank | `blaster.tank.aoe_attack`, `blaster.tank.aoe_pull_mk2`, `blaster.tank.aoe_taunt`, `blaster.tank.single_target_attack`, `blaster.tank.single_target_taunt`, `buff_controller_new`, `proficiency.armor.shield`, `proficiency.weapon.pistol`, `tank_threat_booster` |
| `dual_blaster` | dps | `buff_controller_new`, `dual_blaster.dps.aoe_attack`, `dual_blaster.dps.execution_attack`, `dual_blaster.dps.single_stun`, `dual_blaster.dps.single_target_attack`, `dual_blaster.dps.single_target_dot`, `dual_wield`, `proficiency.weapon.pistol` |
| `dual_blaster` | healer | `buff_controller_new`, `dual_blaster.healer.channel_heal`, `dual_blaster.healer.kolto_shell`, `dual_blaster.healer.single_target_heal`, `dual_blaster.healer.single_target_hot`, `dual_blaster.healer.single_target_mez`, `dual_wield`, `proficiency.weapon.pistol`, `trait.healer.ardent_protector.blaster`, `trait.healer.ardent_protector.passive`, `trait.healer.healers_mark`, `trait.healer.threat_reduction` |
| `dual_blaster` | tank | `buff_controller_new`, `dual_blaster.tank.aoe_attack`, `dual_blaster.tank.aoe_pull_mk2`, `dual_blaster.tank.aoe_taunt`, `dual_blaster.tank.single_target_attack`, `dual_blaster.tank.single_target_taunt`, `dual_wield`, `proficiency.armor.shield`, `proficiency.weapon.pistol`, `tank_threat_booster` |
| `dualsaber_dark` | dps | `buff_controller_new`, `dualsaber_dark.dps.aoe_attack`, `dualsaber_dark.dps.execution_attack`, `dualsaber_dark.dps.single_stun`, `dualsaber_dark.dps.single_target_attack`, `dualsaber_dark.dps.single_target_dot`, `proficiency.weapon.electrostaff`, `proficiency.weapon.polesaber` |
| `dualsaber_dark` | healer | `buff_controller_new`, `dualsaber_dark.healer.channel_heal`, `dualsaber_dark.healer.kolto_shell`, `dualsaber_dark.healer.single_target_heal`, `dualsaber_dark.healer.single_target_hot`, `dualsaber_dark.healer.single_target_mez`, `proficiency.weapon.electrostaff`, `proficiency.weapon.polesaber`, `trait.healer.ardent_protector.lightsaber`, `trait.healer.ardent_protector.passive`, `trait.healer.healers_mark`, `trait.healer.threat_reduction` |
| `dualsaber_dark` | tank | `buff_controller_new`, `dualsaber_dark.tank.aoe_attack`, `dualsaber_dark.tank.aoe_pull_mk2`, `dualsaber_dark.tank.aoe_taunt`, `dualsaber_dark.tank.single_target_attack`, `dualsaber_dark.tank.single_target_taunt`, `proficiency.armor.shield`, `proficiency.weapon.electrostaff`, `proficiency.weapon.polesaber`, `tank_threat_booster` |
| `dualsaber` | dps | `buff_controller_new`, `dualsaber.dps.aoe_attack`, `dualsaber.dps.execution_attack`, `dualsaber.dps.single_stun`, `dualsaber.dps.single_target_attack`, `dualsaber.dps.single_target_dot`, `proficiency.weapon.electrostaff`, `proficiency.weapon.polesaber` |
| `dualsaber` | healer | `buff_controller_new`, `dualsaber.healer.channel_heal`, `dualsaber.healer.kolto_shell`, `dualsaber.healer.single_target_heal`, `dualsaber.healer.single_target_hot`, `dualsaber.healer.single_target_mez`, `proficiency.weapon.electrostaff`, `proficiency.weapon.polesaber`, `trait.healer.ardent_protector.lightsaber`, `trait.healer.ardent_protector.passive`, `trait.healer.healers_mark`, `trait.healer.threat_reduction` |
| `dualsaber` | tank | `buff_controller_new`, `dualsaber.tank.aoe_attack`, `dualsaber.tank.aoe_pull_mk2`, `dualsaber.tank.aoe_taunt`, `dualsaber.tank.single_target_attack`, `dualsaber.tank.single_target_taunt`, `proficiency.armor.shield`, `proficiency.weapon.electrostaff`, `proficiency.weapon.polesaber`, `tank_threat_booster` |
| `dual_wield_lightsaber_dark` | dps | `buff_controller_new`, `dual_wield`, `dualwield_lightsaber_dark.dps.aoe_attack`, `dualwield_lightsaber_dark.dps.execution_attack`, `dualwield_lightsaber_dark.dps.single_stun`, `dualwield_lightsaber_dark.dps.single_target_attack`, `dualwield_lightsaber_dark.dps.single_target_dot`, `proficiency.weapon.lightsaber`, `proficiency.weapon.vibrosword` |
| `dual_wield_lightsaber_dark` | healer | `buff_controller_new`, `dual_wield`, `dualwield_lightsaber_dark.healer.channel_heal`, `dualwield_lightsaber_dark.healer.kolto_shell`, `dualwield_lightsaber_dark.healer.single_target_heal`, `dualwield_lightsaber_dark.healer.single_target_hot`, `dualwield_lightsaber_dark.healer.single_target_mez`, `proficiency.weapon.lightsaber`, `proficiency.weapon.vibrosword`, `trait.healer.ardent_protector.lightsaber`, `trait.healer.ardent_protector.passive`, `trait.healer.healers_mark`, `trait.healer.threat_reduction` |
| `dual_wield_lightsaber_dark` | tank | `buff_controller_new`, `dual_wield`, `dualwield_lightsaber_dark.tank.aoe_attack`, `dualwield_lightsaber_dark.tank.aoe_pull_mk2`, `dualwield_lightsaber_dark.tank.aoe_taunt`, `dualwield_lightsaber_dark.tank.single_target_attack`, `dualwield_lightsaber_dark.tank.single_target_taunt`, `proficiency.armor.shield`, `proficiency.weapon.lightsaber`, `proficiency.weapon.vibrosword`, `tank_threat_booster` |
| `dual_wield_lightsaber` | dps | `buff_controller_new`, `dual_wield`, `dualwield_lightsaber.dps.aoe_attack`, `dualwield_lightsaber.dps.execution_attack`, `dualwield_lightsaber.dps.single_stun`, `dualwield_lightsaber.dps.single_target_attack`, `dualwield_lightsaber.dps.single_target_dot`, `proficiency.weapon.lightsaber`, `proficiency.weapon.vibrosword` |
| `dual_wield_lightsaber` | healer | `buff_controller_new`, `dual_wield`, `dualwield_lightsaber.healer.channel_heal`, `dualwield_lightsaber.healer.kolto_shell`, `dualwield_lightsaber.healer.single_target_heal`, `dualwield_lightsaber.healer.single_target_hot`, `dualwield_lightsaber.healer.single_target_mez`, `proficiency.weapon.lightsaber`, `proficiency.weapon.vibrosword`, `trait.healer.ardent_protector.lightsaber`, `trait.healer.ardent_protector.passive`, `trait.healer.healers_mark`, `trait.healer.threat_reduction` |
| `dual_wield_lightsaber` | tank | `buff_controller_new`, `dual_wield`, `dualwield_lightsaber.tank.aoe_attack`, `dualwield_lightsaber.tank.aoe_pull_mk2`, `dualwield_lightsaber.tank.aoe_taunt`, `dualwield_lightsaber.tank.single_target_attack`, `dualwield_lightsaber.tank.single_target_taunt`, `proficiency.armor.shield`, `proficiency.weapon.lightsaber`, `proficiency.weapon.vibrosword`, `tank_threat_booster` |
| `lightsaber_dark` | dps | `buff_controller_new`, `lightsaber_dark.dps.aoe_attack`, `lightsaber_dark.dps.execution_attack`, `lightsaber_dark.dps.single_stun`, `lightsaber_dark.dps.single_target_attack`, `lightsaber_dark.dps.single_target_dot`, `proficiency.armor.adaptive`, `proficiency.armor.generator`, `proficiency.armor.shield`, `proficiency.weapon.lightsaber`, `proficiency.weapon.vibrosword` |
| `lightsaber_dark` | healer | `buff_controller_new`, `lightsaber_dark.healer.channel_heal`, `lightsaber_dark.healer.kolto_shell`, `lightsaber_dark.healer.single_target_heal`, `lightsaber_dark.healer.single_target_hot`, `lightsaber_dark.healer.single_target_mez`, `proficiency.weapon.lightsaber`, `proficiency.weapon.vibrosword`, `trait.healer.ardent_protector.lightsaber`, `trait.healer.ardent_protector.passive`, `trait.healer.healers_mark`, `trait.healer.threat_reduction` |
| `lightsaber_dark` | tank | `buff_controller_new`, `lightsaber_dark.tank.aoe_attack`, `lightsaber_dark.tank.aoe_pull_mk2`, `lightsaber_dark.tank.aoe_taunt`, `lightsaber_dark.tank.single_target_attack`, `lightsaber_dark.tank.single_target_taunt`, `proficiency.armor.adaptive`, `proficiency.armor.generator`, `proficiency.armor.shield`, `proficiency.weapon.lightsaber`, `proficiency.weapon.vibrosword`, `tank_threat_booster` |
| `lightsaber` | dps | `buff_controller_new`, `lightsaber.dps.aoe_attack`, `lightsaber.dps.execution_attack`, `lightsaber.dps.single_stun`, `lightsaber.dps.single_target_attack`, `lightsaber.dps.single_target_dot`, `proficiency.weapon.lightsaber`, `proficiency.weapon.vibrosword` |
| `lightsaber` | healer | `buff_controller_new`, `lightsaber.healer.channel_heal`, `lightsaber.healer.kolto_shell`, `lightsaber.healer.single_target_heal`, `lightsaber.healer.single_target_hot`, `lightsaber.healer.single_target_mez`, `proficiency.weapon.lightsaber`, `proficiency.weapon.vibrosword`, `trait.healer.ardent_protector.lightsaber`, `trait.healer.ardent_protector.passive`, `trait.healer.healers_mark`, `trait.healer.threat_reduction` |
| `lightsaber` | tank | `buff_controller_new`, `lightsaber.tank.aoe_attack`, `lightsaber.tank.aoe_pull_mk2`, `lightsaber.tank.aoe_taunt`, `lightsaber.tank.single_target_attack`, `lightsaber.tank.single_target_taunt`, `proficiency.armor.shield`, `proficiency.weapon.lightsaber`, `proficiency.weapon.vibrosword`, `tank_threat_booster` |
| `lokin_rakghoul` | dps | `blaster.dps.single_stun`, `buff_controller_new`, `proficiency.weapon.pistol`, `unique.agent.doctor_lokin.bark_controller`, `unique.rakghoul_lokin.dps.aoe_attack`, `unique.rakghoul_lokin.dps.execution_attack`, `unique.rakghoul_lokin.dps.single_target_attack`, `unique.rakghoul_lokin.dps.single_target_dot`, `unique.rakghoul_lokin.dps.transformation_passive` |
| `lokin_rakghoul` | tank | `blaster.tank.aoe_pull_mk2`, `buff_controller_new`, `proficiency.armor.shield`, `proficiency.weapon.pistol`, `tank_threat_booster`, `unique.agent.doctor_lokin.bark_controller`, `unique.rakghoul_lokin.dps.transformation_passive`, `unique.rakghoul_lokin.tank.aoe_attack`, `unique.rakghoul_lokin.tank.aoe_taunt`, `unique.rakghoul_lokin.tank.single_target_attack`, `unique.rakghoul_lokin.tank.single_target_taunt` |
| `non_human_droid` | dps | `buff_controller_new`, `droid.dps.aoe_attack`, `droid.dps.execution_attack`, `droid.dps.single_stun`, `droid.dps.single_target_attack`, `droid.dps.single_target_dot`, `proficiency.weapon.rifle` |
| `non_human_droid` | healer | `buff_controller_new`, `droid.healer.channel_heal`, `droid.healer.kolto_shell`, `droid.healer.single_target_heal`, `droid.healer.single_target_hot`, `droid.healer.single_target_mez`, `proficiency.weapon.rifle`, `trait.healer.ardent_protector.beast`, `trait.healer.ardent_protector.passive`, `trait.healer.healers_mark`, `trait.healer.threat_reduction` |
| `non_human_droid` | tank | `buff_controller_new`, `droid.tank.aoe_attack`, `droid.tank.aoe_pull_mk2`, `droid.tank.aoe_taunt`, `droid.tank.single_target_attack`, `droid.tank.single_target_taunt`, `proficiency.armor.shield`, `proficiency.weapon.rifle`, `tank_threat_booster` |
| `sniper_rifle` | dps | `buff_controller_new`, `proficiency.weapon.rifle`, `proficiency.weapon.sniper`, `sniper_rifle.dps.aoe_attack`, `sniper_rifle.dps.execution_attack`, `sniper_rifle.dps.single_stun`, `sniper_rifle.dps.single_target_attack`, `sniper_rifle.dps.single_target_dot` |
| `sniper_rifle` | healer | `buff_controller_new`, `proficiency.weapon.rifle`, `proficiency.weapon.sniper`, `sniper_rifle.healer.channel_heal`, `sniper_rifle.healer.kolto_shell`, `sniper_rifle.healer.single_target_heal`, `sniper_rifle.healer.single_target_hot`, `sniper_rifle.healer.single_target_mez`, `trait.healer.ardent_protector.blaster`, `trait.healer.ardent_protector.passive`, `trait.healer.healers_mark`, `trait.healer.threat_reduction` |
| `sniper_rifle` | tank | `buff_controller_new`, `proficiency.armor.shield`, `proficiency.weapon.rifle`, `proficiency.weapon.sniper`, `sniper_rifle.tank.aoe_attack`, `sniper_rifle.tank.aoe_pull_mk2`, `sniper_rifle.tank.aoe_taunt`, `sniper_rifle.tank.single_target_attack`, `sniper_rifle.tank.single_target_taunt`, `tank_threat_booster` |
| `techblade_dark` | dps | `buff_controller_new`, `proficiency.weapon.techblade`, `proficiency.weapon.vibrosword`, `techblade_dark.dps.aoe_attack`, `techblade_dark.dps.execution_attack`, `techblade_dark.dps.single_stun`, `techblade_dark.dps.single_target_attack`, `techblade_dark.dps.single_target_dot` |
| `techblade_dark` | heal | `buff_controller_new`, `proficiency.weapon.techblade`, `proficiency.weapon.vibrosword`, `techblade_dark.healer.channel_heal`, `techblade_dark.healer.kolto_shell`, `techblade_dark.healer.single_target_heal`, `techblade_dark.healer.single_target_hot`, `techblade_dark.healer.single_target_mez`, `trait.healer.healers_mark`, `trait.healer.threat_reduction` |
| `techblade_dark` | tank | `buff_controller_new`, `proficiency.armor.shield`, `proficiency.weapon.techblade`, `proficiency.weapon.vibrosword`, `tank_threat_booster`, `techblade_dark.tank.aoe_attack`, `techblade_dark.tank.aoe_pull_mk2`, `techblade_dark.tank.aoe_taunt`, `techblade_dark.tank.single_target_attack`, `techblade_dark.tank.single_target_taunt` |
| `techblade` | dps | `buff_controller_new`, `proficiency.weapon.techblade`, `proficiency.weapon.vibrosword`, `techblade.dps.aoe_attack`, `techblade.dps.execution_attack`, `techblade.dps.single_stun`, `techblade.dps.single_target_attack`, `techblade.dps.single_target_dot` |
| `techblade` | healer | `buff_controller_new`, `proficiency.weapon.techblade`, `proficiency.weapon.vibrosword`, `techblade.healer.channel_heal`, `techblade.healer.kolto_shell`, `techblade.healer.single_target_heal`, `techblade.healer.single_target_hot`, `techblade.healer.single_target_mez`, `trait.healer.ardent_protector.passive`, `trait.healer.ardent_protector.techsaber`, `trait.healer.healers_mark`, `trait.healer.threat_reduction` |
| `techblade` | tank | `buff_controller_new`, `proficiency.armor.shield`, `proficiency.weapon.techblade`, `proficiency.weapon.vibrosword`, `tank_threat_booster`, `techblade.tank.aoe_attack`, `techblade.tank.aoe_pull_mk2`, `techblade.tank.aoe_taunt`, `techblade.tank.single_target_attack`, `techblade.tank.single_target_taunt` |
| `techstaff` | dps | `buff_controller_new`, `proficiency.weapon.electrostaff`, `proficiency.weapon.techstaff`, `techstaff.dps.aoe_attack`, `techstaff.dps.execution_attack`, `techstaff.dps.single_stun`, `techstaff.dps.single_target_attack`, `techstaff.dps.single_target_dot` |
| `techstaff` | healer | `buff_controller_new`, `proficiency.weapon.electrostaff`, `proficiency.weapon.techstaff`, `techblade.healer.single_target_mez`, `techstaff.healer.channel_heal`, `techstaff.healer.kolto_shell`, `techstaff.healer.single_target_heal`, `techstaff.healer.single_target_hot`, `trait.healer.ardent_protector.passive`, `trait.healer.ardent_protector.techsaber`, `trait.healer.healers_mark`, `trait.healer.threat_reduction` |
| `techstaff` | tank | `buff_controller_new`, `proficiency.armor.shield`, `proficiency.weapon.electrostaff`, `proficiency.weapon.techstaff`, `tank_threat_booster`, `techstaff.tank.aoe_attack`, `techstaff.tank.aoe_pull_mk2`, `techstaff.tank.aoe_taunt`, `techstaff.tank.single_target_attack`, `techstaff.tank.single_target_taunt` |

### What the lists have in common

Every damage kit carries an execution attack, a stun, a damage over time, a single-target attack and an area attack.
Every tank kit carries the passive threat booster, a single-target taunt, an area taunt, an area pull, a single-target attack and an area attack.
Every healer kit carries a single-target heal, a channel heal, a heal over time, kolto shell, a mez, the healer's mark and the threat reduction trait.
Every kit also carries `abl.companion.buff_controller_new` and the weapon proficiencies the weapon needs.

The tank kits also carry a shield or generator proficiency. The lightsaber kits carry the adaptive armour proficiency. The two dual-wield gun kits carry `abl.player.dual_wield`.

### Where the families break the pattern

- `lokin_rakghoul` uses `unique.rakghoul_lokin.*` abilities and a `bark_controller`, and it borrows its pull and its stun from the blaster kits.
- `atst` uses `basilisk_*` ability names, and its tank pull has no `_mk2` suffix.
- `techblade_dark` names its healer role `heal` rather than `healer`, and its healer kit is the only one with no `ardent_protector` trait.
- `techstaff.healer` borrows `weapon_set.techblade.healer.single_target_mez`.
- The package name and the ability names disagree in three families. `dual_wield_lightsaber` holds `dualwield_lightsaber` abilities, `dual_wield_lightsaber_dark` holds `dualwield_lightsaber_dark` abilities, and `non_human_droid` holds `droid` abilities.

The four `ardent_protector` traits track the weapon class rather than the companion. `blaster` covers pistols, cannons and sniper rifles, `lightsaber` covers every saber, `techsaber` covers techblades and techstaffs, and `beast` covers the walker and the droid.

### The entry format is the standard one

Each kit is an ordinary ability package. `ablPackageAbilitiesList` (`40000009f4787f5b`) maps an ability id to an entry, and the entry holds the fields `docs/ABILITY-PACKAGES.md` already names. On these entries the AI chance is 1 or 100, the health threshold is unset at −1, and the required level is 1, which suits a kit the player never levels.

One ability's numbers show the scale. `abl.companion.weapon_set.sniper_rifle.dps.execution_attack` has a 20 second cooldown, a 1 second cast, a maximum range of 3.0 in the 10-metre unit, a single-target rule, the animation `rifleshot` and the effect visual `epp.agent.snipe.snipe_cast`.

### The stat packages are two unnamed shared records

The three stat package fields hold one value each across all 180 rows. The tank field holds `7574066a18e88a66`. The damage field and the heal field both hold `0c110bf7d7500853`.

Neither id opens through `tor gom --show`, and neither appears among the named companion or combat records, so the catalog cannot read the records they point at. They are not the standard combat tables, because `cbtStandardDamageInfo` and `cbtStandardHealingInfo` are prototypes with ids of their own.

What the ids say structurally is that the numbers are global. Every companion shares one tank stat package, and both the damage and heal roles share one package. The rest of the companion row varies per companion, and these three fields do not.

## 13. Open questions

1. `cntContactCategory` has 16 values and `cntFollowerCategory` has 18. Neither set has been named, so the contact list's sections are unknown.
2. `npc.companion.mtx.creature.rancor` has an info row and a contact but no string name. Where its name comes from, if anywhere, is not known.
3. The two stat package ids name no record the catalog can open, so their contents are unknown.
4. Why `techblade_dark` has no `ardent_protector` trait and names its role `heal` is not known.
5. Why `techstaff.healer` borrows a techblade mez is not known.
6. Nothing here has been compared with retail play. Every behavioural rule comes from the emulator or from inference.
7. The Sith Warrior row and the Imperial Agent row hold nine entries while the other six rows hold eight. Which companion makes the difference has not been checked.
