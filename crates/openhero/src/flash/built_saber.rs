//! The lightsaber a character built (`saber.txt` in their save folder), given
//! to the body that is dressed as them.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use saber_parts::design::{Design, Hilt};

/// Answers for the hilts of the character being dressed.
pub(crate) fn install() {
    viewer_bodies::custom_saber::set_player_hilt_filter(hilt);
}

/// The save file of the character being dressed: at character select the one
/// whose body is made, else the one being played.
pub(crate) fn path() -> Option<PathBuf> {
    let toon = if crate::charselect::dresses_for_select() {
        Some(crate::charselect::being_dressed()?)
    } else {
        crate::story::current_toon()
    };
    let id = toon.map_or_else(
        || swtor_world::save::DEFAULT_CHAR_ID.to_string(),
        |id| id.to_string(),
    );
    Some(swtor_world::save::saber_path(&input::settings_dir()?, &id))
}

/// Whether the design was changed since the body was last dressed.
static CHANGED: AtomicBool = AtomicBool::new(false);

/// Has the character's body dressed again with the design now in their save
/// folder: after it is saved here, or a save slot is loaded.
pub(crate) fn mark_changed() {
    CHANGED.store(true, Ordering::Relaxed);
}

pub(super) fn take_changed() -> bool {
    CHANGED.swap(false, Ordering::Relaxed)
}

/// The design of the character being played, if they have built one.
pub(super) fn load() -> Option<Design> {
    read(&path()?)
}

fn read(path: &std::path::Path) -> Option<Design> {
    // No file: they have built none.
    let text = std::fs::read_to_string(path).ok()?;
    match Design::parse(&text) {
        Ok(design) => Some(design),
        Err(e) => {
            bevy::log::warn!("{}: {e}", path.display());
            None
        }
    }
}

/// Saves the character's design, or with `None` gives them the game's own
/// hilt back. Their body is then dressed again.
pub(super) fn save(design: Option<&Design>) -> Result<(), String> {
    let path = path().ok_or("there is no settings folder")?;
    let done = match design {
        Some(design) => path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| swtor_world::save::atomic_write_str(&path, &design.to_text())),
        None => match std::fs::remove_file(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            done => done,
        },
    };
    done.map_err(|e| format!("{}: {e}", path.display()))?;
    mark_changed();
    Ok(())
}

fn hilt(off_hand: bool) -> Option<Hilt> {
    if crate::ccs::active() {
        return None;
    }
    load()?.hand(off_hand).cloned()
}
