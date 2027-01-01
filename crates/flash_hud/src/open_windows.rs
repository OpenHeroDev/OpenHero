//! What the movie itself has open: its dialogs, its windows and its right
//! click menu. The HUD thread asks the movie a few times a second and after
//! every click, key or host call. The answer is what is open now, so a lost
//! message cannot leave a window counted as open.

use crate::focus_parts::{clip_at, string};
use crate::{FlashHud, Stage, Value};

const DIALOGS: &str = "_global.as.UI.Window.Dialog.DialogManager.m_dialogManagerInstance";
const WINDOW_STACK: &str =
    "_global.as.UI.Window.WindowManager.WindowManager.m_windowManager.m_openWindowStack";
const CONTEXT_MENU: &str = "_global.as.UI.Component.TreeContextMenu.TreeContextMenuManager\
.m_treeContextMenuManager.m_currentMenu";
/// What opens and closes that menu.
pub(crate) const MENU_MANAGER: &str =
    "_global.as.UI.Component.TreeContextMenu.TreeContextMenuManager.m_treeContextMenuManager";

/// The dialog manager's list of dialogs. A closed dialog leaves a hole in it.
const DIALOG_STACK: &str =
    "_global.as.UI.Window.Dialog.DialogManager.m_dialogManagerInstance.m_dialogStack";

/// More windows than the movie ever has open at once.
const MOST_WINDOWS: usize = 32;

/// Windows that Escape does not close. The movie's list of open windows holds
/// only those it does, so these are asked one by one.
const LONE_WINDOWS: &[(&str, &str)] = &[
    (
        "LootWindow",
        "_global.as.UI.Window.LootWindow.LootWindow.m_lootwindow",
    ),
    (
        "DeathWindow",
        "_global.as.UI.Window.DeathWindow.DeathWindow.m_deathWindowInstance",
    ),
];

/// The mission log and the lists that drop down from a button are in the
/// movie's list of open windows, and the player clicks in them.
/// `MovieWindows` has never counted them, and what it answers decides when the
/// mouse is free, so they are named here instead of in [`CLICKED_WINDOWS`].
const ALSO_CLICKED: &[&str] = &["LogWindow", "PulldownWindow", "PulldownWindowWithTitle"];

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

/// Whether this is the name of one of the movie's own windows that the player
/// clicks in.
pub fn is_clicked_window(name: &str) -> bool {
    CLICKED_WINDOWS.contains(&name)
}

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

/// What an [`OpenWindow`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OpenKind {
    Window,
    /// A question or a message of the movie's dialog manager.
    Dialog,
    /// The menu a right click opens.
    ContextMenu,
    /// The whole screen of character select or creation. It is never in the
    /// list of open windows; only the focus parts use it.
    Screen,
}

/// One thing the movie has open.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct OpenWindow {
    /// The movie's own id for a window, such as `Mail`. A dialog has the id it
    /// was opened with, or `Dialog` without one. The menu is `ContextMenu`.
    pub id: String,
    pub kind: OpenKind,
    /// The path of its clip. Empty when the movie does not say.
    pub path: String,
    /// The player clicks in it. False for a window that only passes by, such
    /// as a conversation's title card.
    pub clicked: bool,
}

/// One question to the movie's script.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ask<'a> {
    Call(&'a str),
    Get(&'a str),
}

/// Reads everything that is open through `ask(path, question)`. The answer has
/// the windows first, then the dialogs and then the menu, each kind from the
/// bottom up.
fn read_open(mut ask: impl FnMut(&str, Ask<'_>) -> Option<Value>) -> Vec<OpenWindow> {
    let mut open = Vec::new();
    for i in 0..MOST_WINDOWS {
        let path = format!("{WINDOW_STACK}.{i}");
        let Some(Value::String(id)) = ask(&path, Ask::Call("getId")) else {
            break;
        };
        // A lone window is asked for below, so it is never listed twice.
        if LONE_WINDOWS.iter().any(|(lone, _)| *lone == id) {
            continue;
        }
        if let Some(path) = shown_clip(&path, &mut ask) {
            open.push(OpenWindow {
                clicked: ALSO_CLICKED.contains(&id.as_str())
                    || CLICKED_WINDOWS.contains(&id.as_str()),
                id,
                kind: OpenKind::Window,
                path,
            });
        }
    }
    for (id, path) in LONE_WINDOWS {
        if let Some(path) = shown_clip(path, &mut ask) {
            open.push(OpenWindow {
                id: (*id).to_string(),
                kind: OpenKind::Window,
                path,
                clicked: true,
            });
        }
    }
    if matches!(
        ask(DIALOGS, Ask::Call("hasDialogsUp")),
        Some(Value::Bool(true))
    ) {
        for i in 0..MOST_WINDOWS {
            let script = format!("{DIALOG_STACK}.{i}");
            let Some(path) = shown_clip(&script, &mut ask) else {
                continue;
            };
            let id = match ask(&script, Ask::Get("dialogId")) {
                Some(Value::String(id)) if !id.is_empty() => id,
                _ => "Dialog".to_string(),
            };
            open.push(OpenWindow {
                id,
                kind: OpenKind::Dialog,
                path,
                clicked: true,
            });
        }
    }
    if let Some(path) = shown_clip(CONTEXT_MENU, &mut ask) {
        open.push(OpenWindow {
            id: "ContextMenu".to_string(),
            kind: OpenKind::ContextMenu,
            path,
            clicked: true,
        });
    }
    open
}

/// The path of the clip of the window whose script is at `path`, when the
/// window is shown. It is empty when the movie does not say it.
fn shown_clip(path: &str, ask: &mut impl FnMut(&str, Ask<'_>) -> Option<Value>) -> Option<String> {
    if !matches!(ask(path, Ask::Call("isVisible")), Some(Value::Bool(true))) {
        return None;
    }
    match ask(path, Ask::Call("getMovieClip")) {
        Some(Value::String(clip)) => Some(clip),
        _ => Some(String::new()),
    }
}

impl FlashHud {
    /// Everything the movie has open, from the bottom of the screen up, so the
    /// last one is on top. A window whose place is unknown counts as on top.
    pub fn open_windows(&mut self) -> Vec<OpenWindow> {
        if self.stage() != Stage::Ready {
            return Vec::new();
        }
        let open = read_open(|path, question| match question {
            Ask::Call(method) => self.call(path, method, Vec::new()),
            Ask::Get(name) => self
                .get(path, name)
                .and_then(|text| string(Some(&text)))
                .map(Value::String),
        });
        if open.len() < 2 {
            return open;
        }
        let Ok(mut player) = self.player.lock() else {
            return open;
        };
        player.mutate_with_update_context(|ctx| {
            let mut placed: Vec<_> = open
                .into_iter()
                .map(|w| {
                    let order = clip_at(ctx, &w.path).map(|(_, order)| order);
                    (order.unwrap_or_else(|| vec![usize::MAX]), w)
                })
                .collect();
            placed.sort_by(|(a, _), (b, _)| a.cmp(b));
            placed.into_iter().map(|(_, w)| w).collect()
        })
    }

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

    /// A movie where the scripts at these paths are shown, as (path, id).
    fn open_with(shown: &[(&str, &str)]) -> Vec<(String, OpenKind, bool)> {
        read_open(|path, question| {
            let (_, id) = shown.iter().find(|(at, _)| *at == path)?;
            match question {
                Ask::Call("isVisible" | "hasDialogsUp") => Some(Value::Bool(true)),
                Ask::Call("getMovieClip") => Some(Value::String(format!("_level0.{id}"))),
                Ask::Call("getId") | Ask::Get("dialogId") => Some(Value::String((*id).to_string())),
                _ => None,
            }
        })
        .into_iter()
        .map(|w| (w.id, w.kind, w.clicked))
        .collect()
    }

    #[test]
    fn the_open_list_has_the_windows_the_stack_leaves_out() {
        let (first, second) = (format!("{WINDOW_STACK}.0"), format!("{WINDOW_STACK}.1"));
        let open = open_with(&[
            (first.as_str(), "ConversationTitleCardManager"),
            (second.as_str(), "LogWindow"),
            (LONE_WINDOWS[0].1, "LootWindow"),
            (LONE_WINDOWS[1].1, "DeathWindow"),
            (CONTEXT_MENU, "menu"),
        ]);
        let expected = [
            ("ConversationTitleCardManager", OpenKind::Window, false),
            ("LogWindow", OpenKind::Window, true),
            ("LootWindow", OpenKind::Window, true),
            ("DeathWindow", OpenKind::Window, true),
            ("ContextMenu", OpenKind::ContextMenu, true),
        ];
        assert_eq!(open, expected.map(|(id, k, c)| (id.to_string(), k, c)));
    }

    #[test]
    fn a_hole_in_the_dialogs_does_not_hide_the_next_one() {
        let (first, third) = (format!("{DIALOG_STACK}.0"), format!("{DIALOG_STACK}.2"));
        let open = open_with(&[
            (DIALOGS, ""),
            (first.as_str(), "Quit"),
            (third.as_str(), ""),
        ]);
        assert_eq!(
            open,
            [
                ("Quit".to_string(), OpenKind::Dialog, true),
                ("Dialog".to_string(), OpenKind::Dialog, true),
            ]
        );
    }

    #[test]
    fn the_windows_only_the_open_list_counts_do_not_change_the_old_answer() {
        for id in ALSO_CLICKED
            .iter()
            .copied()
            .chain(["LootWindow", "DeathWindow"])
        {
            assert!(!CLICKED_WINDOWS.contains(&id));
            assert!(!with(None, &[(id, true)]).any());
        }
    }

    #[test]
    fn the_bits_keep_every_state() {
        for bits in 0..8 {
            assert_eq!(MovieWindows::from_bits(bits).to_bits(), bits);
            assert_eq!(MovieWindows::from_bits(bits).any(), bits != 0);
        }
    }
}
