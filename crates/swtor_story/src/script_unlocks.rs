//! What mission scripts have given a character for good.
//!
//! A script can grant a title, mark an area explored on the map, and unlock a
//! collection entry, a mount or a name decoration. They are kept in
//! `saves/<char_id>/script_unlocks.txt`, one `<kind> <name>` line for each. A
//! save from before this file existed has none, which reads as an empty list.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::save::{atomic_write_str, char_dir};

/// The file's name in the character's save folder.
pub const FILE_NAME: &str = "script_unlocks.txt";

/// What sort of thing was unlocked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum UnlockKind {
    Title,
    /// An area or a part of its map.
    Explored,
    /// A key of the collections table.
    Collection,
    /// A `mnt.*` record.
    Mount,
    /// A row of the table of decorations beside a player's name.
    Flair,
}

impl UnlockKind {
    const ALL: [Self; 5] = [
        Self::Title,
        Self::Explored,
        Self::Collection,
        Self::Mount,
        Self::Flair,
    ];

    fn word(self) -> &'static str {
        match self {
            Self::Title => "title",
            Self::Explored => "explored",
            Self::Collection => "collection",
            Self::Mount => "mount",
            Self::Flair => "flair",
        }
    }
}

/// Everything scripts have unlocked for one character.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScriptUnlocks {
    entries: BTreeSet<(UnlockKind, String)>,
}

fn key(name: &str) -> String {
    name.trim().to_ascii_lowercase()
}

impl ScriptUnlocks {
    pub fn has(&self, kind: UnlockKind, name: &str) -> bool {
        self.entries.contains(&(kind, key(name)))
    }

    /// Adds or takes away an unlock. `false` when nothing changed.
    pub fn set(&mut self, kind: UnlockKind, name: &str, on: bool) -> bool {
        let entry = (kind, key(name));
        if entry.1.is_empty() {
            false
        } else if on {
            self.entries.insert(entry)
        } else {
            self.entries.remove(&entry)
        }
    }

    /// The names of one kind, in order.
    pub fn of(&self, kind: UnlockKind) -> impl Iterator<Item = &str> {
        self.entries
            .iter()
            .filter(move |(k, _)| *k == kind)
            .map(|(_, name)| name.as_str())
    }

    pub fn to_text(&self) -> String {
        self.entries
            .iter()
            .map(|(kind, name)| format!("{} {name}\n", kind.word()))
            .collect()
    }

    /// Reads [`to_text`](Self::to_text)'s lines, passing over any other.
    pub fn from_text(text: &str) -> Self {
        let mut out = Self::default();
        for line in text.lines() {
            if let Some((word, name)) = line.trim().split_once(' ')
                && let Some(kind) = UnlockKind::ALL.into_iter().find(|k| k.word() == word)
            {
                out.set(kind, name, true);
            }
        }
        out
    }
}

pub fn path(settings_dir: &Path, char_id: &str) -> PathBuf {
    char_dir(settings_dir, char_id).join(FILE_NAME)
}

/// A character's unlocks. A missing file reads as none.
pub fn load(settings_dir: &Path, char_id: &str) -> std::io::Result<ScriptUnlocks> {
    match std::fs::read_to_string(path(settings_dir, char_id)) {
        Ok(text) => Ok(ScriptUnlocks::from_text(&text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(ScriptUnlocks::default()),
        Err(e) => Err(e),
    }
}

/// Changes one unlock of a character and saves it. `false` when the character
/// already had it that way. A file that cannot be read is left as it is.
pub fn change(
    settings_dir: &Path,
    char_id: &str,
    kind: UnlockKind,
    name: &str,
    on: bool,
) -> std::io::Result<bool> {
    static WRITING: Mutex<()> = Mutex::new(());
    let _one_at_a_time = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    let mut unlocks = load(settings_dir, char_id)?;
    if !unlocks.set(kind, name, on) {
        return Ok(false);
    }
    std::fs::create_dir_all(char_dir(settings_dir, char_id))?;
    atomic_write_str(&path(settings_dir, char_id), &unlocks.to_text())?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unlocks_come_back_after_a_restart_and_an_old_save_has_none() {
        let dir = std::env::temp_dir().join(format!("oh-unlocks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // An old save has a character folder and no such file.
        std::fs::create_dir_all(char_dir(&dir, "3")).unwrap();
        assert_eq!(load(&dir, "3").unwrap(), ScriptUnlocks::default());

        for (kind, name) in [
            (UnlockKind::Title, "Title_Hero"),
            (UnlockKind::Explored, "4611686033507370314"),
            (UnlockKind::Collection, "-5160415189211621312"),
            (UnlockKind::Mount, "mnt.creature.mawvorr.a01v01"),
            (UnlockKind::Flair, "2"),
        ] {
            assert!(change(&dir, "3", kind, name, true).unwrap());
            assert!(!change(&dir, "3", kind, name, true).unwrap());
            assert!(load(&dir, "3").unwrap().has(kind, name));
        }
        // Another character has none of them.
        assert_eq!(load(&dir, "4").unwrap(), ScriptUnlocks::default());
        assert!(
            change(
                &dir,
                "3",
                UnlockKind::Explored,
                "4611686033507370314",
                false
            )
            .unwrap()
        );
        let back = load(&dir, "3").unwrap();
        assert_eq!(back.of(UnlockKind::Explored).count(), 0);
        assert_eq!(
            back.of(UnlockKind::Title).collect::<Vec<_>>(),
            ["title_hero"]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn lines_it_does_not_know_are_passed_over() {
        let read = ScriptUnlocks::from_text("title a b\nlater thing\nmount\n\n flair 3 \n");
        assert_eq!(read.to_text(), "title a b\nflair 3\n");
    }
}
