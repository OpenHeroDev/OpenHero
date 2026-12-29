//! The questions before leaving a game for the main menu or for the desktop,
//! in the HUD's own dialog (`DialogManager.displayDialog`: title, message,
//! then for each of two buttons its text, the function it calls and how many
//! arguments that takes, and whether the dialog is modal). Escape and the
//! dialog's close button close it without calling either function, so
//! [`Asked::follow`] also counts a closed dialog as a No.

use std::time::{Duration, Instant};

use bevy::prelude::*;
use flash_hud::Value;

use super::Overlay;

/// The function the Yes of "Exit to Main Menu" calls.
pub(super) const CONFIRM_MENU: &str = "cmdOpenHeroConfirmExitToMenu";
/// The function its No calls.
pub(super) const CANCEL_MENU: &str = "cmdOpenHeroCancelExitToMenu";
/// The function the Yes of "Exit to Desktop" calls.
pub(super) const CONFIRM_DESKTOP: &str = "cmdOpenHeroConfirmExitToDesktop";
/// The function its No calls.
pub(super) const CANCEL_DESKTOP: &str = "cmdOpenHeroCancelExitToDesktop";

/// How long the HUD has to show the dialog. Its thread normally needs a few
/// frames.
const SHOW_LIMIT: Duration = Duration::from_secs(3);

/// Where the player wants to go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Question {
    ToMenu,
    ToDesktop,
}

impl Question {
    fn dialog_args(self) -> Vec<Value> {
        let (title, message, confirm, cancel) = match self {
            Self::ToMenu => (
                "Exit to Main Menu",
                "Do you want to leave the game and return to the main menu?",
                CONFIRM_MENU,
                CANCEL_MENU,
            ),
            Self::ToDesktop => (
                "Exit to Desktop",
                "Do you want to quit the game?",
                CONFIRM_DESKTOP,
                CANCEL_DESKTOP,
            ),
        };
        let text = |t: &str| Value::String(t.to_string());
        vec![
            text(title),
            text(message),
            text("Yes"),
            text(confirm),
            Value::Number(0.0),
            text("No"),
            text(cancel),
            Value::Number(0.0),
            Value::Bool(true),
        ]
    }

    /// Leaves the game.
    fn leave(self, commands: &mut Commands) {
        match self {
            Self::ToMenu => commands.insert_resource(crate::charselect::BackToSelect),
            Self::ToDesktop => {
                commands.write_message(AppExit::Success);
            }
        }
    }
}

/// Where the question stands. Only one can be asked at a time.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Asked {
    #[default]
    No,
    /// The HUD was told to show the dialog at this time and has not yet.
    Sent(Instant),
    Shown,
    /// The HUD never showed the dialog.
    NeverShown,
}

/// What a press on one of the exit entries does.
#[derive(Debug, PartialEq, Eq)]
enum Press {
    Ask,
    /// A question is already up.
    Nothing,
    /// No dialog can be shown, so the player leaves without one.
    Leave,
}

impl Asked {
    /// Whether the question counts as an open dialog. This covers the frames
    /// between asking and the HUD showing the dialog.
    pub(super) fn open(self) -> bool {
        matches!(self, Self::Sent(_) | Self::Shown)
    }

    fn press(&mut self, can_show: bool, now: Instant) -> Press {
        if !can_show || *self == Self::NeverShown {
            *self = Self::No;
            return Press::Leave;
        }
        if self.open() {
            return Press::Nothing;
        }
        *self = Self::Sent(now);
        Press::Ask
    }

    /// Follows the movie: `dialog` is whether it has a dialog up now.
    pub(super) fn follow(&mut self, dialog: bool, now: Instant) {
        *self = match *self {
            Self::Sent(_) | Self::NeverShown if dialog => Self::Shown,
            Self::Sent(at) if now.duration_since(at) >= SHOW_LIMIT => Self::NeverShown,
            Self::Shown if !dialog => Self::No,
            same => same,
        };
    }
}

/// Asks the question, unless one is already up. If the HUD cannot show a
/// dialog, the player leaves at once, so quitting is always possible.
pub(super) fn ask(o: &mut Overlay, commands: &mut Commands, question: Question) {
    let status = o.thread.status();
    let can_show =
        o.shown && status.ready && status.failed.is_none() && !crate::charselect::active();
    match o.windows.leaving.press(can_show, Instant::now()) {
        Press::Ask => o
            .thread
            .invoke_function("displayDialog", question.dialog_args()),
        Press::Nothing => {}
        Press::Leave => question.leave(commands),
    }
}

/// The player answered: Yes names the question, No is `None`.
pub(super) fn answer(o: &mut Overlay, commands: &mut Commands, yes: Option<Question>) {
    o.windows.leaving = Asked::No;
    if let Some(question) = yes {
        question.leave(commands);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(question: Question) -> Vec<String> {
        question
            .dialog_args()
            .into_iter()
            .filter_map(|v| match v {
                Value::String(s) => Some(s),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn each_question_has_its_own_words_and_functions() {
        assert_eq!(
            texts(Question::ToDesktop),
            [
                "Exit to Desktop",
                "Do you want to quit the game?",
                "Yes",
                CONFIRM_DESKTOP,
                "No",
                CANCEL_DESKTOP,
            ]
        );
        assert_eq!(
            texts(Question::ToMenu),
            [
                "Exit to Main Menu",
                "Do you want to leave the game and return to the main menu?",
                "Yes",
                CONFIRM_MENU,
                "No",
                CANCEL_MENU,
            ]
        );
        for question in [Question::ToMenu, Question::ToDesktop] {
            let args = question.dialog_args();
            assert_eq!(args.len(), 9);
            assert!(matches!(args[4], Value::Number(n) if n == 0.0));
            assert!(matches!(args[7], Value::Number(n) if n == 0.0));
            assert!(matches!(args[8], Value::Bool(true)), "modal");
        }
    }

    #[test]
    fn a_second_press_does_not_stack_a_dialog() {
        let now = Instant::now();
        let mut asked = Asked::default();
        assert_eq!(asked.press(true, now), Press::Ask);
        assert_eq!(asked.press(true, now), Press::Nothing);
        asked.follow(true, now);
        assert_eq!(asked.press(true, now), Press::Nothing);
    }

    #[test]
    fn the_question_counts_as_open_until_the_dialog_is_gone() {
        let now = Instant::now();
        let mut asked = Asked::default();
        asked.press(true, now);
        asked.follow(false, now);
        assert!(asked.open(), "the HUD has not shown it yet");
        asked.follow(true, now);
        assert!(asked.open());
        // The dialog closed, even if its answer was lost.
        asked.follow(false, now);
        assert_eq!(asked, Asked::No);
        assert_eq!(asked.press(true, now), Press::Ask);
    }

    #[test]
    fn a_dialog_that_never_shows_does_not_block_leaving() {
        let now = Instant::now();
        let mut asked = Asked::default();
        asked.press(true, now);
        asked.follow(false, now + SHOW_LIMIT);
        assert!(!asked.open(), "the camera gets its mouse back");
        assert_eq!(asked.press(true, now + SHOW_LIMIT), Press::Leave);
        assert_eq!(Asked::default().press(false, now), Press::Leave);
    }

    #[test]
    fn only_the_desktop_question_exits_the_program() {
        let exits = |question: Question| {
            let mut world = World::new();
            world.init_resource::<Messages<AppExit>>();
            question.leave(&mut world.commands());
            world.flush();
            (
                !world.resource::<Messages<AppExit>>().is_empty(),
                world.contains_resource::<crate::charselect::BackToSelect>(),
            )
        };
        assert_eq!(exits(Question::ToDesktop), (true, false));
        assert_eq!(exits(Question::ToMenu), (false, true));
    }
}
