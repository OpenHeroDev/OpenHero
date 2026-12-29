//! What the movie itself has open: its dialogs, its windows and its right
//! click menu. The HUD thread asks the movie a few times a second and after
//! every click, key or host call. The answer is what is open now, so a lost
//! message cannot leave a window counted as open.

use crate::{FlashHud, Stage, Value};

const DIALOGS: &str = "_global.as.UI.Window.Dialog.DialogManager.m_dialogManagerInstance";
const WINDOW_STACK: &str =
    "_global.as.UI.Window.WindowManager.WindowManager.m_windowManager.m_openWindowStack";
const CONTEXT_MENU: &str = "_global.as.UI.Component.TreeContextMenu.TreeContextMenuManager\
.m_treeContextMenuManager.m_currentMenu";

/// More windows than the movie ever has open at once.
const MOST_WINDOWS: usize = 32;

/// The ids of the movie's windows that a player clicks in. The movie's list
/// of open windows also holds things that only pass by, such as a
/// conversation's title card, so only these count. Preferences and the vendor
/// are left out, because OpenHero draws its own and tracks them itself.
const CLICKED_WINDOWS: &[&str] = &[
    "ActivitiesWindow",
    "AllianceWindow",
    "AmpRollWindow",
    "AmplifierWindow",
    "Bank",
    "CharacterPreviewWindow",
    "ChatChannelOptions",
    "ColInspectItemWindow",
    "CollectionsWindow",
    "ColorWindow",
    "CompanionGallery",
    "ConquestHistoryWindow",
    "ConversationTransactionWindow",
    "CrewBundlesWindow",
    "CrewCraftingInventoryWindow",
    "CrewCraftingTrainerWindow",
    "CrewCraftingWindow",
    "CrewMissionsWindow",
    "CrewSkillSelectWindow",
    "CrewWindow",
    "CustomerSupportWindow",
    "Datapad",
    "DeconstructionWindow",
    "EditLayoutWindow",
    "ElevatorBoardWindow",
    "EmoteWindow",
    "EpisodeLauncher",
    "FacialReconstructionWindow",
    "FlagshipCommandConsole",
    "FleetDialog",
    "FreeFlightHangar",
    "GalaxyMapWindow",
    "GameOptions",
    "GeneratedContentWindow",
    "GroupFinderFliter",
    "GroupFinderPopUp",
    "GroupFinderRoleSelect",
    "GroupPvPChallengeWindow",
    "GuildBanWindow",
    "GuildBank",
    "GuildCreateWindow",
    "GuildEditProfileWindow",
    "GuildHeraldryWindow",
    "GuildInspectWindow",
    "GuildLogWindow",
    "GuildTagWindow",
    "GuildWindow",
    "Hyperlinks",
    "IconBrowser",
    "InstanceWindow",
    "ItemModification",
    "JoinPanel",
    "Legacy",
    "LegacyInventoryOverflow",
    "LegacyWindow",
    "LoginRewards",
    "MTXCoinPurchaseDialogWindow",
    "MTXDialog",
    "MTXPackExplorerWindow",
    "MTXStoreWindow",
    "Mail",
    "MailViewWindow",
    "MissionGrantWindow",
    "MissionRewardWindow",
    "MissionShareWindow",
    "QuickTravelWindow",
    "SCFFMap",
    "SecureTrade",
    "ShipSheet",
    "SocialWindow",
    "SpaceCombatOptions",
    "SplitStack",
    "StrongholdAccessManagementWindow",
    "StrongholdEditWindow",
    "StrongholdExitWindow",
    "StrongholdManagementWindow",
    "StrongholdRoomUnlockWindow",
    "TaxiWindow",
    "Trainer",
    "TutorialIndexWindow",
    "TutorialViewerWindow",
    "UpsellWindow",
    "VoteKickWindow",
    "WaitingPanel",
    "WardrobeStampModification",
    "WorldMap",
    "legacybank",
];

/// What the movie has open that the player clicks in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MovieWindows {
    /// A question or a message of the movie's dialog manager.
    pub dialog: bool,
    /// The menu a right click opens.
    pub context_menu: bool,
    /// One of the movie's own windows, such as the mailbox.
    pub window: bool,
}

impl MovieWindows {
    pub fn any(self) -> bool {
        self.dialog || self.context_menu || self.window
    }

    /// One number, so the HUD thread hands all three over together.
    pub(crate) fn to_bits(self) -> u64 {
        u64::from(self.dialog) | (u64::from(self.context_menu) << 1) | (u64::from(self.window) << 2)
    }

    pub(crate) fn from_bits(bits: u64) -> Self {
        Self {
            dialog: bits & 1 != 0,
            context_menu: bits & 2 != 0,
            window: bits & 4 != 0,
        }
    }
}

/// Reads the state through `call(path, method)`. Anything but a plain yes
/// counts as closed.
fn read(mut call: impl FnMut(&str, &str) -> Option<Value>) -> MovieWindows {
    let mut yes = |path: &str, method: &str| matches!(call(path, method), Some(Value::Bool(true)));
    let dialog = yes(DIALOGS, "hasDialogsUp");
    let context_menu = yes(CONTEXT_MENU, "isVisible");
    let mut window = false;
    for i in 0..MOST_WINDOWS {
        let path = format!("{WINDOW_STACK}.{i}");
        // The list has no holes, so the first missing entry is its end.
        let Some(Value::String(id)) = call(&path, "getId") else {
            break;
        };
        if CLICKED_WINDOWS.contains(&id.as_str())
            && matches!(call(&path, "isVisible"), Some(Value::Bool(true)))
        {
            window = true;
            break;
        }
    }
    MovieWindows {
        dialog,
        context_menu,
        window,
    }
}

impl FlashHud {
    /// What the movie has open now. Nothing is open until the movie is ready.
    pub fn movie_windows(&mut self) -> MovieWindows {
        if self.stage() != Stage::Ready {
            return MovieWindows::default();
        }
        read(|path, method| self.call(path, method, Vec::new()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A movie with these windows (id, shown) in its list of open windows.
    fn with(dialogs: Option<Value>, stack: &[(&str, bool)]) -> MovieWindows {
        read(|path, method| {
            if path == DIALOGS {
                return dialogs.clone();
            }
            let at: usize = path
                .strip_prefix(WINDOW_STACK)?
                .strip_prefix('.')?
                .parse()
                .ok()?;
            let (id, shown) = stack.get(at)?;
            match method {
                "getId" => Some(Value::String((*id).to_string())),
                "isVisible" => Some(Value::Bool(*shown)),
                _ => None,
            }
        })
    }

    #[test]
    fn a_dialog_counts_only_while_the_movie_says_so() {
        assert!(with(Some(Value::Bool(true)), &[]).dialog);
        for closed in [Some(Value::Bool(false)), Some(Value::Undefined), None] {
            assert_eq!(with(closed, &[]), MovieWindows::default());
        }
    }

    #[test]
    fn a_window_counts_when_it_is_shown_and_clicked_in() {
        assert!(with(None, &[("Mail", true)]).window);
        assert!(
            with(
                None,
                &[("ConversationTitleCardManager", true), ("Mail", true)]
            )
            .window
        );
        assert!(!with(None, &[("Mail", false)]).window);
        assert!(!with(None, &[("ConversationTitleCardManager", true)]).window);
        assert!(!with(None, &[]).window);
    }

    #[test]
    fn a_shown_right_click_menu_counts() {
        let open = read(|path, _| (path == CONTEXT_MENU).then_some(Value::Bool(true)));
        assert!(open.context_menu && open.any());
        assert!(!open.dialog && !open.window);
    }

    #[test]
    fn the_bits_keep_every_state() {
        for bits in 0..8 {
            assert_eq!(MovieWindows::from_bits(bits).to_bits(), bits);
            assert_eq!(MovieWindows::from_bits(bits).any(), bits != 0);
        }
    }
}
