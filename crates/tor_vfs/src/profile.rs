//! Which addons are on (`docs/MODS.md` §2.1): a small text file in
//! OpenHero's settings folder, so an addon can be turned off without moving
//! it out of the override folder.
//!
//! ```text
//! # settings/addons/default.txt
//! on core-hud
//! off sith-tuning
//! ```
//!
//! An addon the file does not name is on, and so is every addon when there is
//! no file. A line for an addon that is not in the folder is kept, so taking
//! one out and putting it back does not forget the choice.
//!
//! There is one profile, `default`. Several are designed in
//! `docs/MODDING-SUPPORT-DESIGN.md` §2.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The only profile there is so far.
pub const DEFAULT: &str = "default";

/// Which addons the player has turned on or off, by id.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Profile {
    chosen: BTreeMap<String, bool>,
}

/// A line of a profile that could not be read. The rest still counts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// 1-based line, or 0 when the whole file is at fault.
    pub line: usize,
    pub message: String,
}

/// Where the default profile is saved: `addons/default.txt` in the settings
/// folder (`OPENHERO_SETTINGS`, else `OpenHero/settings` in the platform's
/// data folder, the same one `input::settings_dir` names).
pub fn default_path() -> Option<PathBuf> {
    let settings = match std::env::var_os("OPENHERO_SETTINGS") {
        Some(dir) => PathBuf::from(dir),
        None => crate::overrides::data_dir()?.join("settings"),
    };
    Some(settings.join("addons").join(format!("{DEFAULT}.txt")))
}

impl Profile {
    /// Whether the addon `id` is on. One never chosen about is.
    pub fn is_on(&self, id: &str) -> bool {
        self.chosen.get(id).copied().unwrap_or(true)
    }

    pub fn set(&mut self, id: &str, on: bool) {
        self.chosen.insert(id.to_string(), on);
    }

    /// Reads a profile's text, and what in it could not be read. An addon
    /// named twice is as its last line says.
    pub fn parse(text: &str) -> (Profile, Vec<Problem>) {
        let mut profile = Profile::default();
        let mut problems = vec![];
        for (n, raw) in text.lines().enumerate() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let mut words = line.split_whitespace();
            let on = match words.next() {
                Some("on") => Some(true),
                Some("off") => Some(false),
                _ => None,
            };
            match (on, words.next(), words.next()) {
                (Some(on), Some(id), None) => profile.set(id, on),
                _ => problems.push(Problem {
                    line: n + 1,
                    message: format!("`{line}` is not `on <id>` or `off <id>`"),
                }),
            }
        }
        (profile, problems)
    }

    pub fn to_text(&self) -> String {
        let mut out = String::from("# Which addons are on. One that is not listed here is on.\n");
        for (id, on) in &self.chosen {
            out += &format!("{} {id}\n", if *on { "on" } else { "off" });
        }
        out
    }

    /// The profile saved at `path`. With no file every addon is on; a file
    /// that is there and cannot be read is reported.
    pub fn load(path: &Path) -> (Profile, Vec<Problem>) {
        match std::fs::read_to_string(path) {
            Ok(text) => Profile::parse(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Profile::default(), vec![]),
            Err(e) => (
                Profile::default(),
                vec![Problem {
                    line: 0,
                    message: format!("cannot be read ({e}), so every addon is on"),
                }],
            ),
        }
    }

    /// Saves the profile whole or not at all: it is written beside `path`
    /// and moved into place.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let part = path.with_extension("txt.part");
        std::fs::write(&part, self.to_text())?;
        std::fs::rename(&part, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_addon_not_listed_is_on() {
        let (p, problems) = Profile::parse("off tuning # for now\non hud\n\noff\nmaybe x\n");
        assert!(!p.is_on("tuning"));
        assert!(p.is_on("hud") && p.is_on("never-heard-of"));
        let lines: Vec<usize> = problems.iter().map(|p| p.line).collect();
        assert_eq!(lines, [4, 5], "a bad line costs only itself");
    }

    #[test]
    fn a_choice_survives_a_restart() {
        let d = crate::tests::tempdir::Dir::new();
        let path = d.0.join("settings/addons/default.txt");
        assert_eq!(Profile::load(&path), (Profile::default(), vec![]));
        let mut p = Profile::default();
        p.set("tuning", false);
        p.set("hud", true);
        p.save(&path).unwrap();
        assert_eq!(Profile::load(&path), (p.clone(), vec![]));
        p.set("tuning", true);
        p.save(&path).unwrap();
        assert!(Profile::load(&path).0.is_on("tuning"));
        // Not text: said, and nothing is turned off by it.
        std::fs::write(&path, [0xff, 0xfe, 0x00]).unwrap();
        let (p, problems) = Profile::load(&path);
        assert_eq!((p, problems.len()), (Profile::default(), 1));
    }
}
