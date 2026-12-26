//! The lightsaber a character built (`saber.txt` in their save folder), given
//! to the body that is dressed as them.

use std::path::PathBuf;

use saber_parts::design::{Design, Hilt};

/// Answers for the hilts of the character being dressed.
pub(crate) fn install() {
    viewer_bodies::custom_saber::set_player_hilt_filter(hilt);
}

/// The save file of the character being dressed: at character select the one
/// on show, else the one being played.
fn path() -> Option<PathBuf> {
    let toon = if crate::charselect::active() {
        Some(crate::charselect::shown()?)
    } else {
        crate::story::current_toon()
    };
    let id = toon.map_or_else(
        || swtor_world::save::DEFAULT_CHAR_ID.to_string(),
        |id| id.to_string(),
    );
    Some(swtor_world::save::saber_path(&input::settings_dir()?, &id))
}

fn hilt(off_hand: bool) -> Option<Hilt> {
    if crate::ccs::active() {
        return None;
    }
    let path = path()?;
    // No file: they have built none.
    let text = std::fs::read_to_string(&path).ok()?;
    match Design::parse(&text) {
        Ok(design) => design.hand(off_hand).cloned(),
        Err(e) => {
            bevy::log::warn!("{}: {e}", path.display());
            None
        }
    }
}
