# ActionScript and Scaleform HUD census

> This is a record of 5 December 2026, with the galaxy map added on 22 December, not the current state. Source paths were updated after the crates were split, and line numbers are from the audit date. For the current interface, see [UI-INTERFACE-SPEC.md](UI-INTERFACE-SPEC.md) and [DOCKED-BEVY-PANELS.md](DOCKED-BEVY-PANELS.md).

This document records the 2026-12-05 census of SWTOR's Scaleform HUD (`ui_hud.gfx` and its loaded `bwaui_*.gfx` movies) against OpenHero's `flash_hud` and `openhero` integration on the `flash-hud-complete` branch (now merged into `main`). Subsequent `main` commits also wired map-page trigger links (`1762ea3`, `252efb4`) and Phase 0 HUD optimizations (`8bd4900`, `OPT-01`, `OPT-03`). The counts also include the galaxy map, which was wired on 2026-12-22 ([`GALAXY-MAP-SPEC.md`](GALAXY-MAP-SPEC.md)).

## Coverage totals

`ui_hud.gfx` exports 1,177 ActionScript 2 classes. Across those classes, the census counted 1,405 unique `ExternalInterface.call` entries and 984 `registerInvokeListener` events.

| Interface surface | Total in `ui_hud.gfx` | Handled or sent by OpenHero | Remaining gaps |
| --- | --- | --- | --- |
| `gets*` / `Get*` host queries | 595 | 104 | 491 |
| `cmd*` UI commands | 729 | 41 | 688 |
| Other `ExternalInterface` calls | 81 | 2 | 79 |
| `registerInvokeListener` events | 984 | 56 | 928 |
| `InvokeFunctions` direct calls | 1,195 | 12 | 1,183 |

The exhaustive machine-generated list of every covered call lives in [`docs/census/flash-hud-coverage.txt`](census/flash-hud-coverage.txt), and the exhaustive list of all 491 unhandled `gets*` queries, 688 unhandled `cmd*` commands, 79 unhandled other `ExternalInterface` calls, and 928 unsent `registerInvokeListener` events lives in [`docs/census/flash-hud-gaps.txt`](census/flash-hud-gaps.txt).

## Mismatches found and fixed

1. **Conversation subtitle styling used `invoke` instead of `invoke_function`.** `onConversationSubtitleColorChange`, `onConversationSubtitleBackgroundColorChange`, and `onConversationAlphaBackgroundChange` are defined as `InvokeFunctions` rather than `registerInvokeListener` events. Switching all three calls in `crates/flash_hud/src/lib.rs` to `invoke_function` restored live subtitle color and background opacity updates.
2. **Two host handlers had mismatched names.** `cmdToggleCrewSkillsWindow` in `crates/openhero/src/flash/mod.rs` was corrected to `cmdToggleCrewSkillWindow` (singular `Skill`). `GetPlayerCanUseHideHelmet` in `crates/flash_hud/src/lib.rs` was replaced with the actual queries `getsVanityHiddenHelmet`, `getsCompanionVanityHiddenHelmet`, `getsColorMatchPaidPermission`, and `getsHasArmorProficiency`.
3. **World Map close button and map bounds were unwired.** `WorldMap` (`as.UI.Window.WorldMap.WorldMap.m_instance`) does not live in `_newWindows`, so `reveal_loaded_panel_windows` in `third_party/ruffle/core/src/external.rs` now wires `WorldMap`'s `window.btnClose` and `closeWindow` events directly to `onCloseButtonReleased`. `crates/flash_hud/src/lib.rs` also answers `getsRequestMapBounds`, `getsQuickTravelMapNoteData`, `getsPlanetaryEventData`, `getsHasPerk`, `getsInstanceAvailability`, `getsInstanceFriends`, `getsInstanceGuildMembers`, and `getsInstanceIsPvp`.
4. **Core panel queries returned `Undefined`.** `crates/flash_hud/src/lib.rs` now answers `getsHexColorFromInt`, `getsGuiCurrency`, `getsCreditEscrowAmount`, `getsAllCraftingStashItems`, `getsAuctionSubcategories`, `getsBaseLegacyInventoryOverflowData`, `getsAbilityRechargeTimeRemaining`, `getsGroupMode`, and `getsCanReset`.
5. **Fallback serif font was missing.** `register_swtor_fonts` in `crates/flash_hud/src/lib.rs` now maps `DefaultFont::Serif` to `SWTOREuro`, resolving the `"Times New Roman"` missing device-font warning.

## Remaining unanswered queries in active panels

World Map and Inventory now have zero unanswered `gets*` queries. The complete list of the 96 remaining unanswered `gets*` queries in active panels is below, grouped by subsystem.

- **Abilities and Disciplines (5):** `getsAbilityContainerCount`, `getsDisciplineChoices`, `getsDisciplineProgressionTreeInfo`, `getsDisciplineTreeLevels`, `getsDisciplineUtilityInfo`.
- **Character Sheet, Companions, and Inspect (35):** `getsActiveEraDetails`, `getsCharacterRenameState`, `getsCompanionDamageStat`, `getsCompanionDamageTooltip`, `getsCompanionEquipmentSlotInfo`, `getsCompanionEquipmentSlots`, `getsCompanionSupportStat`, `getsCompanionSupportTooltip`, `getsCompanionSurvivabilityStat`, `getsCompanionSurvivabilityTooltip`, `getsCompanionUnifyColorInfo`, `getsDeeplinkForSystemWithFQN`, `getsHasDuelWieldProficiency`, `getsHasShipCompanions`, `getsInspectCharacterLevel`, `getsInspectCharacterName`, `getsInspectDamageStat`, `getsInspectEquipmentSlotInfo`, `getsInspectEquipmentSlots`, `getsInspectItemRankStat`, `getsInspectOriginClassName`, `getsInspectOutfitStamps`, `getsInspectSupportStat`, `getsInspectSurvivabilityStat`, `getsLegacyTitlesData`, `getsPlayerHasShip`, `getsPlayerIsDarksideCorruptionShown`, `getsPlayerIsMountColorMatchEnabled`, `getsPlayerOutfitDetails`, `getsPlayerTitlesData`, `getsPlayerUnifyColorInfo`, `getsUnlockedFlairs`, `getsVanityLegacyNamePaidPermission`, `getsVanitySelectTitlePaidPermission`, `getsWardrobeInfo`.
- **Chat (1):** `getsGUIPlayerOptions`.
- **Icon and Item Tooltips (`IconButtonId`, 26):** `getsAbilityIconData`, `getsBOETime`, `getsCollectionAssociatedItemBindingsDataByItem`, `getsDelayedForSellback`, `getsEnhancementItemColors`, `getsEnhancementItemSlotName`, `getsEnhancementPipData`, `getsGalacticCommandDisintegrateCurrencyTooltipData`, `getsGalacticCommandDisintegrateItemTooltipData`, `getsItemAmplifiers`, `getsItemAuctionSubcategory`, `getsItemCartelRarity`, `getsItemReputationInfo`, `getsItemResearchAvailable`, `getsItemRestrictions`, `getsItemSetBonusInfo`, `getsLegacyUnlockIconData`, `getsLgcPerkTooltipAwardReq`, `getsLgcPerkTooltipGeneral`, `getsLgcPerkTooltipPurchaseReq`, `getsLgcUnlockTooltipAwardReq`, `getsLgcUnlockTooltipGeneral`, `getsLgcUnlockTooltipPurchaseReq`, `getsPerkIconData`, `getsPerkUnockLocIDsWithPassFail`, `getsPermanentBindTime`.
- **Mission Log, Codex, Conquest, and Achievements (24):** `getsAchievementTrackerDetails`, `getsCodexCategories`, `getsCodexCategoryCodices`, `getsCodexCrossTotals`, `getsCodexDetails`, `getsCodexPlanetaryCompletion`, `getsCodexTotals`, `getsConqueredPlanets`, `getsConquestAchievementData`, `getsConquestEventStatus`, `getsConquestPlanetScoreboard`, `getsConquestPlanets`, `getsDeepLinksForAssetWithTag`, `getsGuildConquestStatus`, `getsGuildConquestTopMemberList`, `getsIsContributingToGuildConquestPoints`, `getsMissionRewardParams`, `getsPersonalStatusAndRewards`, `getsStoryEraSummary`, `getsStoryEras`, `getsStrongholdBonus`, `getsTweakableFloat`, `getsTweakableInteger`, `getsWorldEventBonus`.
- **Mission Tracker (2):** `getsActiveEraDetails`, `getsScaledQuestDifficultyForMember`.
- **Portraits and Space Combat (3):** `getsSpaceCombatVehicleHealth`, `getsSpaceCombatVehiclePortrait`, `getsSpaceCombatVehicleShieldEnergy`.

## Scaleform and Ruffle findings

- **SWF tag conversion.** `crates/flash_hud/src/convert.rs` translates Scaleform `DefineSubImage` (`1008`) into `DefineBitsLossless2` (`36`) from `DefineExternalImage2` (`1009`) texture atlases, strips `ExporterInfo` (`1000`) and `SetBackgroundColor` (`9`), and preserves all standard SWF tags unchanged (`DefineSprite` `39`, `ExportAssets` `56`, `DoInitAction` `59`, `ImportAssets2` `71`, `DefineScalingGrid` `78`, and `DefineShape4` `83`).
- **Stretched tab-header text.** Scaleform `Button` and `SWTORButtonBar` resize tabs by changing `_xscale` on the button clip. When a tab switches timeline frames or loads asynchronously before `Constraints` binds the active `textField`, the child `EditText` inherits the parent's horizontal stretch. `fix_stretched_edit_texts` in `third_party/ruffle/core/src/external.rs` counter-scales visible `EditText` clips whose world `a / d` ratio falls outside `1.0 ± 0.02` (within `0.08..=12.0`), expands `bounds.width` by the same ratio, and adjusts `_x` when `bounds.x_min` is non-zero.
- **Render target sizing.** Ruffle keeps an `img://rtt_*` `BitmapData` at the dimensions it had when `BitmapData.loadBitmap` first created it. Initializing `img://rtt_worldmap` at `1024x1024` and `img://rtt_smallmap` at `256x256` with bilinear filtering prevents low-resolution lock-in before the background area map loader finishes.
- **Known minor log warnings.** `bwaui_lib_icons.swf` references a missing export `recal.png` (ID 8), and opening `bwaui_panel_currency.gfx` or `bwaui_panel_mission_inventory.gfx` still triggers `Avm1::pop: Stack underflow` warnings inside Ruffle's AVM1 runtime when currency or mission-item lists are empty.
