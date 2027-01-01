//! The interface presets: where every part of the HUD is, how large it is and
//! whether it shows. SWTOR ships some, the player's SWTOR client may have more,
//! and those that the player saves here are OpenHero's own files.
//!
//! The Interface Editor is SWTOR's own movie. Its `GUIProfileManager` asks the
//! host through `_root.profileExist`, `saveGUIProfile`, `loadGUIProfile` and
//! `deleteGUIProfile`, and compares the numbers it gets back ([`answer`]).
//!
//! The host keeps which preset is in use ([`InUse`]) and writes it down, so
//! that the next start begins with it. A combat style can have a preset of its
//! own ([`style_presets`]).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::game::{self, GameData, OptionValue, ProfileOption};
use crate::style_presets::{self, Choices, SHARED, StyleLayout, Target};

/// The numbers the movie compares the answers with.
pub(crate) mod answer {
    pub const OK: f64 = 0.0;
    /// One that SWTOR ships. The editor does not save over it.
    pub const SHIPPED: f64 = 1.0;
    /// One of the player's. The editor asks before it saves over it.
    pub const PLAYERS: f64 = 2.0;
    pub const FILE_ERROR: f64 = 3.0;
    pub const CALL_ERROR: f64 = 4.0;
    pub const NOT_FOUND: f64 = 6.0;
}

/// Options by window and name, each with its value as text.
pub(crate) type Options = BTreeMap<(String, String), String>;

/// The preset of a new installation.
pub(crate) const DEFAULT: &str = "default";
/// What a preset is called that the player did not name, while the
/// character's name is not known.
const UNNAMED: &str = "My Interface";
/// In every preset that OpenHero saves with the HUD scale in it. Earlier builds
/// left the scale at 100% there, whatever it was.
pub(crate) const HAS_SCALE: &str = "OpenHero: GlobalScale is the HUD scale";

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Preset {
    /// One that SWTOR ships, by the name of its file.
    Shipped(String),
    /// A file that OpenHero saved.
    Own(PathBuf),
    /// A file of the player's SWTOR client.
    Client(PathBuf),
}

/// Where the presets are.
#[derive(Debug, Clone)]
pub(crate) struct Presets {
    /// Those that SWTOR ships, by the name it shows and the name of the file.
    shipped: Vec<(String, String)>,
    /// New ones are saved here.
    own: PathBuf,
    /// Nothing is changed here.
    client: Option<PathBuf>,
    /// The one the client used last.
    client_used: Option<String>,
    /// Where the name of the shared one is written down. Every combat style
    /// without a preset of its own uses it.
    used: Option<PathBuf>,
    /// The presets that the player chose for single combat styles.
    pub(crate) styles: Choices,
}

impl Presets {
    pub(crate) fn of(game: &GameData) -> Self {
        let root = game.install_root();
        let client = root
            .as_deref()
            .and_then(game::find_swtor_settings_dir)
            .map(|settings| settings.join("GUIProfiles"));
        Self {
            shipped: game.default_profiles(),
            own: own_folder(),
            client_used: client
                .as_ref()
                .and(root.as_deref())
                .and_then(|root| game::discover_profiles(root).1),
            client,
            used: input::settings_dir().map(|dir| dir.join("interface_preset.txt")),
            styles: Choices::read(input::settings_dir().map(|dir| dir.join(style_presets::FILE))),
        }
    }

    #[cfg(test)]
    pub(crate) fn in_folder(folder: &Path) -> Self {
        Self {
            shipped: vec![
                ("Default".into(), DEFAULT.into()),
                ("Retro Interface".into(), "retro".into()),
            ],
            own: folder.join("own"),
            client: Some(folder.join("client")),
            client_used: None,
            used: Some(folder.join("interface_preset.txt")),
            styles: Choices::read(Some(folder.join(style_presets::FILE))),
        }
    }

    /// Those that SWTOR ships, by the name it shows and the name of the file.
    pub(crate) fn shipped(&self) -> &[(String, String)] {
        &self.shipped
    }

    fn shipped_file(&self, name: &str) -> Option<&str> {
        self.shipped
            .iter()
            .find(|(shown, file)| {
                file.eq_ignore_ascii_case(name) || shown.eq_ignore_ascii_case(name)
            })
            .map(|(_, file)| file.as_str())
    }

    /// The names of the player's own, in the order of the alphabet.
    pub(crate) fn players(&self) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        for folder in std::iter::once(&self.own).chain(&self.client) {
            for file in presets_in(folder) {
                if let Some(name) = file.file_stem().and_then(|s| s.to_str())
                    && self.shipped_file(name).is_none()
                    && !names.iter().any(|n| n.eq_ignore_ascii_case(name))
                {
                    names.push(name.to_string());
                }
            }
        }
        names.sort_by_key(|name| name.to_lowercase());
        names
    }

    /// The names to choose from, SWTOR's first, and which one `used` is.
    pub(crate) fn choices(&self, used: &str) -> (Vec<String>, usize) {
        let mut names: Vec<String> = self
            .shipped
            .iter()
            .map(|(shown, _)| shown.clone())
            .collect();
        names.extend(self.players());
        let shown = self.shown(used);
        let at = names
            .iter()
            .position(|name| name.eq_ignore_ascii_case(shown));
        (names, at.unwrap_or(0))
    }

    /// The name that the player sees for this preset.
    fn shown<'a>(&'a self, name: &'a str) -> &'a str {
        self.shipped
            .iter()
            .find(|(_, file)| file.eq_ignore_ascii_case(name))
            .map_or(name, |(shown, _)| shown)
    }

    /// The presets chosen for single combat styles, by the names the player
    /// sees. One that is no longer there is in it too.
    pub(crate) fn shown_choices(&self) -> BTreeMap<String, String> {
        self.styles
            .presets()
            .iter()
            .map(|(style, name)| (style.clone(), self.shown(name).to_string()))
            .collect()
    }

    /// The name that SWTOR's movie knows this preset by: for its own presets
    /// that of the file, and for the player's the letters the file has.
    pub(crate) fn movie_name(&self, name: &str) -> Option<String> {
        match self.find(name)? {
            Preset::Shipped(file) => Some(file),
            Preset::Own(file) | Preset::Client(file) => {
                Some(file.file_stem()?.to_str()?.to_string())
            }
        }
    }

    /// Whether the preset is there and its file holds options.
    fn can_be_used(&self, name: &str) -> bool {
        match self.find(name) {
            Some(Preset::Shipped(_)) => true,
            Some(Preset::Own(file) | Preset::Client(file)) => {
                std::fs::read_to_string(file).is_ok_and(|xml| !game::parse_profile(&xml).is_empty())
            }
            None => false,
        }
    }

    /// The preset that this combat style shows: the one the player chose for
    /// it, or the shared one. The shared one also stands in for a preset that
    /// was deleted, renamed or damaged, and the player's choice stays written
    /// down for when it is back.
    pub(crate) fn of_style(&self, style: &str) -> Target {
        let own = self
            .styles
            .preset(style)
            .filter(|name| self.can_be_used(name))
            .and_then(|name| self.movie_name(name));
        match own {
            Some(name) => Target {
                slot: style.to_string(),
                name,
            },
            None => {
                let name = self.to_start_with();
                Target {
                    slot: SHARED.to_string(),
                    name: self.movie_name(&name).unwrap_or(name),
                }
            }
        }
    }

    /// The player chose this preset while playing this style, in the editor for
    /// example. It becomes the style's own if the style had one of its own or
    /// has a default of its own. Otherwise it becomes the shared one. Returns
    /// which of the two it is.
    pub(crate) fn choose_by_hand(&mut self, style: &StyleLayout, name: &str) -> String {
        let own = !style.key.is_empty()
            && (style.has_default() || self.styles.preset(&style.key).is_some());
        if own {
            self.styles.choose(&style.key, Some(name));
            style.key.clone()
        } else {
            self.choose_shared(name);
            SHARED.to_string()
        }
    }

    /// The styles without a preset of their own use this one from now on.
    pub(crate) fn choose_shared(&mut self, name: &str) {
        if self.written().as_deref() != Some(name) {
            self.styles.note_scale(SHARED, None);
        }
        self.note_used(name);
    }

    /// The preset of this name. One that SWTOR ships comes first, as in SWTOR.
    pub(crate) fn find(&self, name: &str) -> Option<Preset> {
        let name = tidy(name);
        if let Some(file) = self.shipped_file(&name) {
            return Some(Preset::Shipped(file.to_string()));
        }
        file_in(&self.own, &name)
            .map(Preset::Own)
            .or_else(|| file_in(self.client.as_ref()?, &name).map(Preset::Client))
    }

    /// Saves one of the player's own. A file with the same name in the SWTOR
    /// client's folder stays as it is, and OpenHero uses its own from then on.
    pub(crate) fn save(&self, name: &str, xml: &str) -> std::io::Result<()> {
        let name = tidy(name);
        if !is_a_file_name(&name) || self.shipped_file(&name).is_some() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "no preset can have this name",
            ));
        }
        std::fs::create_dir_all(&self.own)?;
        let file =
            file_in(&self.own, &name).unwrap_or_else(|| self.own.join(format!("{name}.xml")));
        // Under another name first: a save that fails half way leaves the old
        // preset as it was.
        let part = self.own.join(format!(".{name}.part"));
        std::fs::write(&part, xml)?;
        std::fs::rename(&part, file)
    }

    /// Deletes one that OpenHero saved, and says what the movie is told.
    pub(crate) fn delete(&self, name: &str) -> f64 {
        match self.find(name) {
            Some(Preset::Own(file)) => match std::fs::remove_file(file) {
                Ok(()) => answer::OK,
                Err(_) => answer::FILE_ERROR,
            },
            // The movie then says that it cannot be changed.
            Some(Preset::Shipped(_) | Preset::Client(_)) => answer::FILE_ERROR,
            None => answer::NOT_FOUND,
        }
    }

    /// A name that no preset has, for one that the player did not name. SWTOR
    /// takes the character's name and a number.
    pub(crate) fn free_name(&self, character: Option<&str>) -> String {
        let character = character.map(tidy).filter(|name| is_a_file_name(name));
        let base = character.as_deref().unwrap_or(UNNAMED);
        (1..)
            .map(|n| format!("{base} {n}"))
            .find(|name| self.find(name).is_none())
            .unwrap_or_default()
    }

    /// The name of the shared preset, as it was written down last.
    fn written(&self) -> Option<String> {
        self.used
            .as_ref()
            .and_then(|file| std::fs::read_to_string(file).ok())
            .map(|text| text.trim().to_string())
            .filter(|name| !name.is_empty())
    }

    /// Writes down which preset the shared one is, if that never was. A name
    /// that is written down stays, also when its preset is missing.
    pub(crate) fn note_start(&self, name: &str) {
        if self.written().is_none() {
            self.note_used(name);
        }
    }

    /// The shared preset to start with: the one that was in use last. If that was
    /// never written down, it is the one the player saved last, and without any
    /// the one the SWTOR client used last.
    pub(crate) fn to_start_with(&self) -> String {
        let written = self.written();
        let newest = || {
            presets_in(&self.own)
                .into_iter()
                .filter_map(|file| {
                    let when = file.metadata().and_then(|m| m.modified()).ok()?;
                    Some((when, file.file_stem()?.to_str()?.to_string()))
                })
                .max()
                .map(|(_, name)| name)
        };
        written
            .or_else(newest)
            .or_else(|| self.client_used.clone())
            .filter(|name| self.find(name).is_some())
            .unwrap_or_else(|| DEFAULT.to_string())
    }

    /// Writes down which one is the shared preset.
    fn note_used(&self, name: &str) {
        let Some(file) = &self.used else {
            return;
        };
        let written = file
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(file, format!("{name}\n")));
        if let Err(error) = written {
            eprintln!(
                "SWTOR HUD interface preset: {name} is in use, but not written down: {error}"
            );
        }
    }

    /// Earlier builds saved the player's interface under the name of one of
    /// SWTOR's when the editor was closed. Such a file could never be loaded
    /// again. It gets a name of its own here.
    pub(crate) fn bring_back(&self) {
        for file in presets_in(&self.own) {
            let Some(name) = file.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if self.shipped_file(name).is_none() {
                continue;
            }
            let free = if self.find(UNNAMED).is_none() {
                UNNAMED.to_string()
            } else {
                self.free_name(None)
            };
            match std::fs::rename(&file, self.own.join(format!("{free}.xml"))) {
                Ok(()) => eprintln!(
                    "SWTOR HUD interface preset: one was saved as {name}, which is SWTOR's own. It is called {free} now"
                ),
                Err(error) => eprintln!(
                    "SWTOR HUD interface preset: one was saved as {name}, which is SWTOR's own, and cannot be renamed: {error}"
                ),
            }
        }
    }
}

/// The options with their values in the kinds that a preset file gives them.
pub(crate) fn typed(options: &Options) -> Vec<ProfileOption> {
    options
        .iter()
        .map(|((bucket, option), value)| ProfileOption {
            bucket: bucket.clone(),
            option: option.clone(),
            value: match value.as_str() {
                "true" => OptionValue::Bool(true),
                "false" => OptionValue::Bool(false),
                text => match text.parse::<f64>() {
                    Ok(number) => OptionValue::Number(number),
                    Err(_) => OptionValue::Text(text.to_string()),
                },
            },
        })
        .collect()
}

/// A value as [`Options`] has it.
pub(crate) fn text_of(value: &OptionValue) -> String {
    match value {
        OptionValue::Bool(on) => on.to_string(),
        OptionValue::Number(number) => format!("{number}"),
        OptionValue::Text(text) => text.clone(),
    }
}

/// The folder where OpenHero saves the player's presets.
fn own_folder() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(std::env::temp_dir);
    base.join("openhero").join("GUIProfiles")
}

/// The preset files in a folder.
fn presets_in(folder: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|file| {
            file.extension()
                .is_some_and(|ending| ending.eq_ignore_ascii_case("xml"))
        })
        .collect()
}

/// The file of a preset. Small and capital letters are the same in a name, as
/// they are for SWTOR. The path has the letters that the file has on the disk:
/// where the system takes either for the same file (Windows and macOS), asking
/// for it by `name` would give back the letters of `name`.
fn file_in(folder: &Path, name: &str) -> Option<PathBuf> {
    if !is_a_file_name(name) {
        return None;
    }
    let files = presets_in(folder);
    let named = |same: fn(&str, &str) -> bool| {
        files
            .iter()
            .find(|file| {
                file.file_stem()
                    .and_then(|s| s.to_str())
                    .is_some_and(|stem| same(stem, name))
            })
            .cloned()
    };
    named(|stem, name| stem == name)
        .or_else(|| named(str::eq_ignore_ascii_case))
        // The system can know more letters to be the same, such as É and é.
        .or_else(|| Some(folder.join(format!("{name}.xml"))).filter(|file| file.is_file()))
}

/// The name without the ending of its file. The movie writes "undefined" where
/// it does not know the character's name.
pub(crate) fn tidy(name: &str) -> String {
    let name = name.trim();
    let name = match name.len().checked_sub(4) {
        Some(at) if name.is_char_boundary(at) && name[at..].eq_ignore_ascii_case(".xml") => {
            name[..at].trim_end()
        }
        _ => name,
    };
    match name.strip_prefix("undefined") {
        Some(rest) if rest.is_empty() || rest.starts_with(' ') => format!("{UNNAMED}{rest}"),
        _ => name.to_string(),
    }
}

/// Whether a file can have this name in every system OpenHero runs on.
fn is_a_file_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && !name.starts_with('.')
        && !name.contains(|c: char| c.is_control() || r#"/\:*?"<>|"#.contains(c))
}

/// The preset in use, and what it holds.
#[derive(Debug, Clone, Default)]
pub(crate) struct InUse {
    pub name: String,
    /// The options as they were when it was saved or loaded last. The X of the
    /// editor goes back to them.
    pub options: Options,
}

/// What the movie has done with the presets since the last look.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Step {
    /// It saved one, which is the one in use now.
    Saved,
    /// It wants this one.
    Load(String),
    /// It gives up what was changed since the preset was saved or loaded.
    Back,
    /// It wants the combat style's own default preset.
    StyleDefault,
    /// The combat style's own preset was deleted while it was in use.
    OwnIsGone,
}

/// The preset choices for the host, and the HUD scale when the preset or the
/// editor has changed it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PresetNews {
    /// The names to choose from, SWTOR's first.
    pub names: Vec<String>,
    /// Which of them is in use.
    pub used: usize,
    pub scale: Option<f64>,
    /// Which of them the combat styles without a preset of their own use.
    pub shared: usize,
    /// The presets that the player chose for single combat styles, by
    /// [`StyleLayout::key`]. A name that is not in `names` is a preset that is
    /// missing.
    pub of_styles: BTreeMap<String, String>,
    /// The combat style that the interface shows now has a preset of its own
    /// and uses it.
    pub own: bool,
    /// The preset in use has the first two quickbars switched off.
    pub main_bars_off: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An empty folder for one test.
    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("openhero_presets_{name}"));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(folder.join("client")).expect("a folder for the test");
        folder
    }

    #[test]
    fn a_preset_is_saved_over_and_nothing_else_is_left() {
        let at = folder("save");
        let presets = Presets::in_folder(&at);
        presets.save("Mine", "<one/>").expect("saved");
        presets.save("mine.xml", "<two/>").expect("saved again");
        let files = presets_in(&at.join("own"));
        assert_eq!(files.len(), 1, "one name in any letters is one preset");
        assert_eq!(std::fs::read_to_string(&files[0]).unwrap(), "<two/>");
        assert_eq!(files[0].file_name().unwrap(), "Mine.xml");
        assert_eq!(std::fs::read_dir(at.join("own")).unwrap().count(), 1);
        assert_eq!(presets.players(), ["Mine"]);
        for wrong in [
            "", " ", "../Mine", "a/b", ".hidden", "Default", "RETRO", "a\nb",
        ] {
            assert!(presets.save(wrong, "<x/>").is_err(), "{wrong:?}");
        }
    }

    #[test]
    fn swtors_presets_come_first_and_the_clients_are_only_read() {
        let at = folder("find");
        let presets = Presets::in_folder(&at);
        let theirs = at.join("client").join("Craigers 3.xml");
        std::fs::write(&theirs, "<theirs/>").unwrap();
        assert_eq!(
            presets.find("Retro Interface"),
            Some(Preset::Shipped("retro".into()))
        );
        assert_eq!(
            presets.find("craigers 3"),
            Some(Preset::Client(theirs.clone()))
        );
        assert_eq!(presets.delete("Craigers 3"), answer::FILE_ERROR);
        assert_eq!(presets.delete("default"), answer::FILE_ERROR);
        assert_eq!(presets.delete("nobody"), answer::NOT_FOUND);

        presets.save("Craigers 3", "<ours/>").unwrap();
        assert!(matches!(presets.find("Craigers 3"), Some(Preset::Own(_))));
        assert_eq!(presets.players(), ["Craigers 3"], "it is listed once");
        assert_eq!(presets.delete("Craigers 3"), answer::OK);
        assert_eq!(std::fs::read_to_string(&theirs).unwrap(), "<theirs/>");

        presets.save("a bar", "<x/>").unwrap();
        let (names, used) = presets.choices("retro");
        assert_eq!(names, ["Default", "Retro Interface", "a bar", "Craigers 3"]);
        assert_eq!(used, 1);
        assert_eq!(presets.choices("A BAR").1, 2);
        assert_eq!(presets.choices("gone").1, 0);
    }

    #[test]
    fn the_next_start_begins_with_the_preset_that_was_used_last() {
        let at = folder("start");
        let mut presets = Presets::in_folder(&at);
        assert_eq!(presets.to_start_with(), DEFAULT);
        std::fs::write(at.join("client").join("Theirs.xml"), "<x/>").unwrap();
        presets.client_used = Some("Theirs".into());
        assert_eq!(presets.to_start_with(), "Theirs");

        // Never written down: the one that was saved last.
        presets.save("Newer", "<x/>").unwrap();
        presets.save("Older", "<x/>").unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        std::fs::File::options()
            .write(true)
            .open(at.join("own").join("Older.xml"))
            .and_then(|file| file.set_modified(old))
            .unwrap();
        assert_eq!(presets.to_start_with(), "Newer");

        presets.note_used("Older");
        assert_eq!(presets.to_start_with(), "Older");
        presets.note_used(DEFAULT);
        assert_eq!(presets.to_start_with(), DEFAULT, "SWTOR's own counts too");
        presets.note_used("Older");
        presets.delete("Older");
        assert_eq!(presets.to_start_with(), DEFAULT, "it is gone");
    }

    const XML: &str = r#"<GUIProfile Version="5"><QuickBar1><scale Type="3" Value="1" /></QuickBar1></GUIProfile>"#;

    /// A style, with a default preset of its own or without.
    fn style(key: &str, default: bool) -> StyleLayout {
        let option = ProfileOption {
            bucket: "QuickBar1".into(),
            option: "enabled".into(),
            value: OptionValue::Bool(false),
        };
        StyleLayout {
            key: key.into(),
            default_name: String::new(),
            layout: if default { vec![option] } else { Vec::new() },
        }
    }

    fn shows(presets: &Presets, key: &str) -> (String, String) {
        let Target { slot, name } = presets.of_style(key);
        (slot, name)
    }

    #[test]
    fn each_style_has_its_own_choice_and_the_others_share_one() {
        let at = folder("styles");
        let mut presets = Presets::in_folder(&at);
        let shared = |name: &str| (SHARED.to_string(), name.to_string());
        assert_eq!(shows(&presets, "classic"), shared(DEFAULT));
        for name in ["One", "Two", "Three"] {
            presets.save(name, XML).unwrap();
        }
        // Without a choice, all styles go on sharing one preset.
        assert_eq!(
            presets.choose_by_hand(&style("classic", false), "One"),
            SHARED
        );
        for key in ["classic", "action", "tactical"] {
            assert_eq!(shows(&presets, key), shared("One"));
        }
        // A style with a default of its own gets what is chosen in it.
        let tactical = style("tactical", true);
        assert_eq!(presets.choose_by_hand(&tactical, "Two"), "tactical");
        assert_eq!(
            shows(&presets, "tactical"),
            ("tactical".into(), "Two".into())
        );
        assert_eq!(shows(&presets, "action"), shared("One"));
        // So does one that has a preset of its own already.
        presets.styles.choose("action", Some("Retro Interface"));
        assert_eq!(shows(&presets, "action"), ("action".into(), "retro".into()));
        presets.choose_by_hand(&style("action", false), "three");
        assert_eq!(shows(&presets, "action"), ("action".into(), "Three".into()));
        assert_eq!(shows(&presets, "classic"), shared("One"));
        // The next start reads the same.
        let again = Presets::in_folder(&at);
        for key in ["classic", "action", "tactical"] {
            assert_eq!(shows(&again, key), shows(&presets, key));
        }
    }

    #[test]
    fn a_missing_preset_is_stood_in_for_and_stays_chosen() {
        let at = folder("missing");
        let mut presets = Presets::in_folder(&at);
        for name in ["Shared", "Mine"] {
            presets.save(name, XML).unwrap();
        }
        presets.choose_shared("Shared");
        presets.styles.choose("action", Some("Mine"));
        let file = at.join("own").join("Mine.xml");
        let away = at.join("own").join("Renamed.xml");
        std::fs::rename(&file, &away).unwrap();
        assert_eq!(shows(&presets, "action").1, "Shared");
        let again = Presets::in_folder(&at);
        assert_eq!(again.shown_choices()["action"], "Mine");
        std::fs::rename(&away, &file).unwrap();
        assert_eq!(shows(&again, "action"), ("action".into(), "Mine".into()));
        // A file without options would show no interface at all.
        std::fs::write(&file, "no preset").unwrap();
        assert_eq!(shows(&again, "action").1, "Shared");

        // The name of a shared preset that is missing stays written down too.
        presets.delete("Shared");
        assert_eq!(shows(&presets, "classic").1, DEFAULT);
        presets.note_start(DEFAULT);
        assert_eq!(presets.written().as_deref(), Some("Shared"));
    }

    #[test]
    fn a_preset_saved_under_swtors_name_comes_back() {
        let at = folder("bring_back");
        let presets = Presets::in_folder(&at);
        std::fs::create_dir_all(at.join("own")).unwrap();
        std::fs::write(at.join("own").join("default.xml"), "<moved/>").unwrap();
        assert_eq!(presets.to_start_with(), DEFAULT);
        presets.bring_back();
        assert_eq!(presets.players(), ["My Interface"]);
        assert_eq!(presets.to_start_with(), "My Interface");
        // One more goes beside it.
        std::fs::write(at.join("own").join("Default.xml"), "<again/>").unwrap();
        presets.bring_back();
        assert_eq!(presets.players(), ["My Interface", "My Interface 1"]);
        presets.bring_back();
        assert_eq!(presets.players().len(), 2);
    }

    #[test]
    fn a_preset_without_a_name_gets_the_characters() {
        let at = folder("free_name");
        let presets = Presets::in_folder(&at);
        assert_eq!(presets.free_name(Some("Satele")), "Satele 1");
        presets.save("satele 1", "<x/>").unwrap();
        assert_eq!(presets.free_name(Some("Satele")), "Satele 2");
        assert_eq!(presets.free_name(None), "My Interface 1");
        assert_eq!(presets.free_name(Some("")), "My Interface 1");
        assert_eq!(tidy("undefined 7"), "My Interface 7");
        assert_eq!(tidy(" Undefined Hero.XML "), "Undefined Hero");
        assert_eq!(tidy("undefinedly"), "undefinedly");
    }
}
