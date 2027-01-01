//! Which interface preset each combat style uses.
//!
//! A style without a preset of its own uses the shared one, which
//! [`crate::presets`] writes down in `interface_preset.txt`. The choices of
//! the other styles are in [`FILE`], one on each line:
//!
//! ```text
//! tactical preset My Interface 2
//! tactical scale 1.1
//! shared scale 1
//! ```
//!
//! The scale is the HUD scale that was in force when the player last left that
//! preset for the one of another style. A line that this build does not know
//! stays in the file.

use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::game::ProfileOption;

/// The name of the file in the settings folder.
pub(crate) const FILE: &str = "interface_preset_styles.txt";

/// The place of the preset that the styles without one of their own use. No
/// style has this name.
pub(crate) const SHARED: &str = "shared";

/// A combat style, as far as the interface is concerned.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StyleLayout {
    /// The style's name in the file, such as `tactical`. It is one word.
    pub key: String,
    /// What the style's own default preset is called. Nothing for a style that
    /// has none.
    pub default_name: String,
    /// What the style's own default preset changes on the shared preset.
    pub layout: Vec<ProfileOption>,
}

impl StyleLayout {
    /// Whether the style has a default preset of its own.
    pub(crate) fn has_default(&self) -> bool {
        !self.layout.is_empty()
    }
}

/// The preset a style is to show.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Target {
    /// The style's own name, or [`SHARED`].
    pub slot: String,
    pub name: String,
}

/// The player's choices.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Choices {
    file: Option<PathBuf>,
    presets: BTreeMap<String, String>,
    scales: BTreeMap<String, f64>,
    /// Lines that this build does not know.
    others: Vec<String>,
}

impl Choices {
    /// The choices in this file. Without the file, no style has a preset of its
    /// own.
    pub(crate) fn read(file: Option<PathBuf>) -> Self {
        let Some(file) = file else {
            return Self::default();
        };
        match std::fs::read_to_string(&file) {
            Ok(text) => Self {
                file: Some(file),
                ..Self::from_text(&text)
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Self {
                file: Some(file),
                ..Self::default()
            },
            Err(error) => {
                // It is not written over, so that the choices in it are not lost.
                eprintln!(
                    "SWTOR HUD interface preset: {} cannot be read: {error}",
                    file.display()
                );
                Self::default()
            }
        }
    }

    fn from_text(text: &str) -> Self {
        let mut out = Self::default();
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
            let mut parts = line.splitn(3, ' ');
            let (style, what) = (parts.next(), parts.next());
            let value = parts.next().map_or("", str::trim);
            match (style, what) {
                (Some(style), Some("preset")) if !value.is_empty() => {
                    out.presets.insert(style.to_string(), value.to_string());
                }
                (Some(style), Some("scale")) if value.parse::<f64>().is_ok_and(f64::is_finite) => {
                    let scale = value.parse::<f64>().unwrap_or(1.0).clamp(0.5, 1.5);
                    out.scales.insert(style.to_string(), scale);
                }
                _ => out.others.push(line.to_string()),
            }
        }
        out
    }

    fn to_text(&self) -> String {
        let mut out = String::new();
        for (style, name) in &self.presets {
            out.push_str(&format!("{style} preset {name}\n"));
        }
        for (style, scale) in &self.scales {
            out.push_str(&format!("{style} scale {scale}\n"));
        }
        for line in &self.others {
            out.push_str(&format!("{line}\n"));
        }
        out
    }

    fn save(&self) {
        let Some(file) = &self.file else {
            return;
        };
        // Under another name first: a save that fails half way leaves the old
        // choices as they were.
        let part = file.with_extension("part");
        let written = file
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&part, self.to_text()))
            .and_then(|()| std::fs::rename(&part, file));
        if let Err(error) = written {
            eprintln!(
                "SWTOR HUD interface preset: the presets of the combat styles are not written down: {error}"
            );
        }
    }

    /// The preset that the player chose for this style. It can be one that is
    /// no longer there.
    pub(crate) fn preset(&self, style: &str) -> Option<&str> {
        self.presets.get(style).map(String::as_str)
    }

    pub(crate) fn presets(&self) -> &BTreeMap<String, String> {
        &self.presets
    }

    /// Gives the style this preset, or none of its own. The scale noted for it
    /// belonged to the preset before, so it goes.
    pub(crate) fn choose(&mut self, style: &str, name: Option<&str>) {
        if style.is_empty() || style == SHARED {
            return;
        }
        let before = self.clone();
        if self.preset(style) != name {
            self.scales.remove(style);
        }
        match name {
            Some(name) => self.presets.insert(style.to_string(), name.to_string()),
            None => self.presets.remove(style),
        };
        if *self != before {
            self.save();
        }
    }

    /// The HUD scale that the preset in this place had when the player left it.
    pub(crate) fn scale(&self, slot: &str) -> Option<f64> {
        self.scales.get(slot).copied()
    }

    pub(crate) fn note_scale(&mut self, slot: &str, scale: Option<f64>) {
        let before = self.scale(slot);
        match scale.filter(|s| s.is_finite()) {
            Some(scale) => self.scales.insert(slot.to_string(), scale),
            None => self.scales.remove(slot),
        };
        if self.scale(slot) != before {
            self.save();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("openhero_style_presets_{name}"));
        let _ = std::fs::remove_dir_all(&folder);
        folder.join(FILE)
    }

    #[test]
    fn the_choices_come_back_as_they_were_saved() {
        let file = file("round");
        let mut choices = Choices::read(Some(file.clone()));
        assert!(choices.presets().is_empty(), "there is no file yet");
        choices.choose("tactical", Some("My  Interface 2"));
        choices.choose("action", Some("Crosshair preset"));
        choices.note_scale(SHARED, Some(1.1));
        let read = Choices::read(Some(file.clone()));
        assert_eq!(read, choices);
        assert_eq!(read.preset("tactical"), Some("My  Interface 2"));
        assert_eq!(read.preset("action"), Some("Crosshair preset"));
        assert_eq!(read.preset("classic"), None);
        assert_eq!(read.scale(SHARED), Some(1.1));
        // Only the file itself is left.
        assert_eq!(
            std::fs::read_dir(file.parent().unwrap()).unwrap().count(),
            1
        );

        choices.choose("tactical", None);
        let read = Choices::read(Some(file));
        assert_eq!(read.preset("tactical"), None);
        assert_eq!(read.preset("action"), Some("Crosshair preset"));
    }

    #[test]
    fn a_line_from_another_build_stays_and_a_broken_one_does_no_harm() {
        let file = file("others");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(
            &file,
            "space preset Cockpit\ntactical colour blue\n\naction preset\naction scale NaN\nclassic scale 9\n",
        )
        .unwrap();
        let mut choices = Choices::read(Some(file.clone()));
        assert_eq!(choices.preset("space"), Some("Cockpit"));
        assert_eq!(choices.preset("action"), None);
        assert_eq!(choices.scale("action"), None);
        assert_eq!(choices.scale("classic"), Some(1.5));
        choices.choose("classic", Some("Mine"));
        let text = std::fs::read_to_string(&file).unwrap();
        for line in [
            "space preset Cockpit",
            "tactical colour blue",
            "classic preset Mine",
        ] {
            assert!(text.lines().any(|l| l == line), "{line}: {text}");
        }
    }

    #[test]
    fn a_scale_goes_with_the_preset_it_was_noted_for() {
        let mut choices = Choices::default();
        choices.choose("action", Some("One"));
        choices.note_scale("action", Some(1.2));
        choices.choose("action", Some("One"));
        assert_eq!(choices.scale("action"), Some(1.2), "the same preset");
        choices.choose("action", Some("Two"));
        assert_eq!(choices.scale("action"), None);
    }

    #[test]
    fn a_file_that_cannot_be_read_is_not_written_over() {
        let file = file("unreadable");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, [0xff, 0xfe, 0x00]).unwrap();
        let mut choices = Choices::read(Some(file.clone()));
        choices.choose("action", Some("One"));
        assert_eq!(choices.preset("action"), Some("One"), "for this run");
        assert_eq!(std::fs::read(&file).unwrap(), [0xff, 0xfe, 0x00]);
    }
}
