//! What mission scripts change about the played character.
//!
//! Titles, explored areas and unlocks are saved here at once. Changes to the
//! combat styles, the discipline and the level wait in a queue. The
//! `openhero` crate takes them, because it holds the character's loadouts.

use std::path::Path;
use std::sync::Mutex;

use bevy::prelude::*;
use swtor_story::script_unlocks::{self, UnlockKind};

/// A change to the character's combat style, discipline or level.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CharacterRequest {
    /// The character gains a second combat style (`class.pc.advanced.*`).
    AddStyle(String),
    /// The character's own style (`class.pc.advanced.*`) becomes its mirror.
    MirrorStyle(String),
    /// A discipline (`dis.*`) of the style the character fights with.
    SetDiscipline(String),
    /// The abilities and the bar are built again.
    ReloadAbilities,
    /// The character rises to this level.
    RaiseLevel(u8),
}

/// Each request with the character who played when the script ran.
static REQUESTS: Mutex<Vec<(Option<u32>, CharacterRequest)>> = Mutex::new(Vec::new());

pub fn push(request: CharacterRequest) {
    let toon = (openhero_state::hooks().current_toon)();
    if let Ok(mut q) = REQUESTS.lock() {
        q.push((toon, request));
    }
}

/// Takes the requests made for `toon`. Those of a character who has left are
/// dropped.
pub fn take(toon: Option<u32>) -> Vec<CharacterRequest> {
    let Ok(mut q) = REQUESTS.lock() else {
        return Vec::new();
    };
    std::mem::take(&mut *q)
        .into_iter()
        .filter_map(|(of, request)| {
            if of != toon {
                warn!("hydra_runner: {request:?} was for character {of:?}, who left");
            }
            (of == toon).then_some(request)
        })
        .collect()
}

pub fn is_empty() -> bool {
    REQUESTS.lock().is_ok_and(|q| q.is_empty())
}

/// Saves an unlock for the played character, or takes it away.
pub fn save_unlock(kind: UnlockKind, name: &str, on: bool) {
    let Some(dir) = ::input::settings_dir() else {
        return;
    };
    let char_id = (openhero_state::hooks().current_toon)().map_or_else(
        || swtor_story::save::DEFAULT_CHAR_ID.to_string(),
        |id| id.to_string(),
    );
    save_unlock_in(&dir, &char_id, kind, name, on);
}

fn save_unlock_in(dir: &Path, char_id: &str, kind: UnlockKind, name: &str, on: bool) {
    match script_unlocks::change(dir, char_id, kind, name, on) {
        Ok(changed) => info!("hydra_runner: {kind:?} {name} is {on} (changed: {changed})"),
        Err(e) => warn!("hydra_runner: {kind:?} {name} was not saved: {e}"),
    }
}

/// The level a `Boost To Max Level` argument stands for. The scripts use two.
/// `Five` stands in an event named `Boost_75`. `Six` stands in the newer boost,
/// made when the highest level was 80.
pub fn boost_level(arg: &str) -> Option<u8> {
    match arg.trim() {
        "chrInGameBoost_Five" => Some(75),
        "chrInGameBoost_Six" => Some(80),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_goes_only_to_the_character_it_was_made_for() {
        let _guard = crate::hydra_runner::test_guard();
        let me = (openhero_state::hooks().current_toon)();
        let _ = take(me);
        push(CharacterRequest::ReloadAbilities);
        assert!(!is_empty());
        assert!(take(Some(4_000_000)).is_empty());
        assert!(is_empty());
        push(CharacterRequest::RaiseLevel(75));
        assert_eq!(take(me), [CharacterRequest::RaiseLevel(75)]);
    }

    #[test]
    fn the_two_boosts_in_the_scripts_have_levels() {
        assert_eq!(boost_level("chrInGameBoost_Five"), Some(75));
        assert_eq!(boost_level("chrInGameBoost_Six"), Some(80));
        assert_eq!(boost_level("chrInGameBoost_One"), None);
    }

    #[test]
    fn an_unlock_is_written_to_the_character_s_folder() {
        let dir = std::env::temp_dir().join(format!("oh-req-unlock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        save_unlock_in(&dir, "9", UnlockKind::Title, "title_a", true);
        let read = script_unlocks::load(&dir, "9").unwrap();
        assert!(read.has(UnlockKind::Title, "title_a"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
