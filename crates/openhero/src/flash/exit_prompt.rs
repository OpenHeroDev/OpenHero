//! The question before leaving a game for the main menu, in the HUD's own
//! dialog (`DialogManager.displayDialog`: title, message, then for each of
//! two buttons its text, the function it calls and how many arguments that
//! takes, and whether the dialog is modal). Escape presses the second button.

use flash_hud::Value;

use super::Overlay;

/// The function the dialog's Yes calls.
pub(super) const CONFIRM: &str = "cmdOpenHeroConfirmExitToMenu";
/// The function its No (and Escape) calls.
pub(super) const CANCEL: &str = "cmdOpenHeroCancelExitToMenu";

pub(super) fn ask(o: &Overlay) {
    o.thread.invoke_function("displayDialog", dialog_args());
}

fn dialog_args() -> Vec<Value> {
    let text = |t: &str| Value::String(t.to_string());
    vec![
        text("Exit to Main Menu"),
        text("Do you want to leave the game and return to the main menu?"),
        text("Yes"),
        text(CONFIRM),
        Value::Number(0.0),
        text("No"),
        text(CANCEL),
        Value::Number(0.0),
        Value::Bool(true),
    ]
}
