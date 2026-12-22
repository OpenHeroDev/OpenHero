//! The `as.InvokeFunctions` methods that set state before they dispatch to
//! `m_invokes`: `as.Variables*`, or for `onChangedTargetId` the target that
//! `onChangedTargetLevel` writes to.
//!
//! Calling these through `as.Invokes.dispatchInvokeEvent` skips the
//! `as.VariablesPlayer` / `as.VariablesTarget` updates; routing them through
//! `as.InvokeFunctions` matches `swtor.exe`.

use std::collections::HashSet;
use std::sync::{OnceLock, RwLock};

fn extra_mutators() -> &'static RwLock<HashSet<String>> {
    static EXTRA: OnceLock<RwLock<HashSet<String>>> = OnceLock::new();
    EXTRA.get_or_init(|| RwLock::new(HashSet::new()))
}

/// Register an additional `as.InvokeFunctions` method name at runtime so custom
/// menus or patches can route variable-mutating calls through `invoke_function`.
pub fn register_variable_mutator(name: impl Into<String>) {
    if let Ok(mut set) = extra_mutators().write() {
        set.insert(name.into());
    }
}

/// Register multiple additional `as.InvokeFunctions` method names at runtime.
pub fn register_variable_mutators<I, S>(names: I)
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    if let Ok(mut set) = extra_mutators().write() {
        for name in names {
            set.insert(name.into());
        }
    }
}

/// Returns `true` if `name` mutates `as.Variables*` in `as.InvokeFunctions`
/// and must be called via `invoke_function` rather than `dispatchInvokeEvent`.
pub fn mutates_variables(name: &str) -> bool {
    if is_builtin_mutator(name) {
        return true;
    }
    extra_mutators()
        .read()
        .is_ok_and(|set| set.contains(name))
}

fn is_builtin_mutator(name: &str) -> bool {
    matches!(
        name,
        "guiPlayerHasShipCompanions"
            | "onChangedBadgesEarned"
            | "onChangedCompanionInfluence"
            | "onChangedCompanionStatusOverrides"
            | "onChangedInspectMaxHealth"
            | "onChangedInspectValor"
            | "onChangedMTXSCartelCoins"
            | "onChangedMVPVotes"
            | "onChangedPartyCurrentElo"
            | "onChangedPartyHighestElo"
            | "onChangedPartyLosses"
            | "onChangedPartyWins"
            | "onChangedPlayerEnergyStyle"
            | "onChangedPlayerKills"
            | "onChangedPlayerMaxHealth"
            | "onChangedPlayerValor"
            | "onChangedSkillsCrewIdSelected"
            | "onChangedSoloCurrentElo"
            | "onChangedSoloHighestElo"
            | "onChangedSoloLosses"
            | "onChangedSoloWins"
            | "onChangedTargetId"
            | "onChangedTotalPVPWins"
            | "onCompanionQuickbarToggle"
            | "onGroupPvPChallengeCreateStateDataUpdated"
            | "onPlayerIsOnAShipUpdate"
            | "onPlayerStaminaUpdate"
            | "onSetGuiPlayerWorldMapName"
            | "onSetPlayerLFGComment"
            | "onStaminaStatus"
            | "setActiveEventBonuses"
            | "setAreaID"
            | "setChosenAlignment"
            | "setCommandLevelFlairTier"
            | "setCompanionActive"
            | "setCompanionClass"
            | "setCompanionGroupBlocked"
            | "setCompanionId"
            | "setCompanionIsMounted"
            | "setCompanionLevel"
            | "setCompanionName"
            | "setCompanionNameWithGender"
            | "setCompanionRole"
            | "setCompanionSummonable"
            | "setFreeFlightModeEnabled"
            | "setGroupLeaderID"
            | "setGuildPrestige"
            | "setGuildRank"
            | "setGuildWindowState"
            | "setInspectClass"
            | "setInspectCommandRank"
            | "setInspectEquippedItemRating"
            | "setInspectItemRating"
            | "setInspectLevel"
            | "setInspectName"
            | "setInstanceNameID"
            | "setIsInTutorialArea"
            | "setIsTutorialEnable"
            | "setLegacyPlayerID"
            | "setLegacyPrestige"
            | "setLocalPlayersInviteAuthority"
            | "setPlayerClass"
            | "setPlayerCommandPoints"
            | "setPlayerCommandRank"
            | "setPlayerDiscipline"
            | "setPlayerEquippedItemRating"
            | "setPlayerFaction"
            | "setPlayerGuildBankPermissions"
            | "setPlayerGuildCreditAllowance"
            | "setPlayerGuildPermissions"
            | "setPlayerHasDisassemble"
            | "setPlayerId"
            | "setPlayerInFlashpoint"
            | "setPlayerInWarzone"
            | "setPlayerIsResting"
            | "setPlayerLegacyLevel"
            | "setPlayerLegacyMaxXp"
            | "setPlayerLegacySurname"
            | "setPlayerLegacyXp"
            | "setPlayerLevel"
            | "setPlayerMoney"
            | "setPlayerName"
            | "setPlayerNameWithGender"
            | "setPlayerPosition"
            | "setPlayerRestXp"
            | "setPlayerStoryClass"
            | "setPlayerTaxiState"
            | "setPlayerXp"
            | "setPlayerXpNeeded"
            | "setRemainingGuildBankCredits"
            | "setSpaceCombatModeEnabled"
            | "setSpaceQueueStatus"
            | "setSubscriptionLevel"
            | "setWarzoneQueueStatus"
            | "setZoneName"
            | "updateDisciplineModifyStatus"
            | "updateGroupFinderQueueState"
            | "updateScoreboardMedalThresholds"
            | "updateTotalGamesLeftToBeRanked"
    )
}
