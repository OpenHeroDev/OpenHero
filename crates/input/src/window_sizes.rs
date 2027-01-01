//! The sizes the player gave to single windows with the bar in their top edge.

use std::collections::BTreeMap;

use crate::options::{MENU_SCALE_MAX, MENU_SCALE_MIN};

const FILE: &str = "window_sizes.txt";

/// The windows with a size of their own, in percent. The others have the size
/// all windows have ([`crate::options::Menu::menu_scale_value`]).
///
/// OpenHero's windows are here by their id, and SWTOR's by the name the movie
/// has for them, such as `LogWindow`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WindowSizes(BTreeMap<String, u32>);

impl WindowSizes {
    /// The window's own size, 1 for 100%.
    pub fn get(&self, window: &str) -> Option<f32> {
        self.0.get(window).map(|percent| *percent as f32 / 100.0)
    }

    /// Gives the window a size of its own, or takes it away. Answers whether
    /// that changed anything.
    pub fn set(&mut self, window: &str, percent: Option<u32>) -> bool {
        let Some(percent) = percent else {
            return self.0.remove(window).is_some();
        };
        let percent = percent.clamp(MENU_SCALE_MIN, MENU_SCALE_MAX);
        self.0.insert(window.to_string(), percent) != Some(percent)
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Each window with its size in percent.
    pub fn iter(&self) -> impl Iterator<Item = (&str, u32)> {
        self.0
            .iter()
            .map(|(window, percent)| (window.as_str(), *percent))
    }

    /// One line for each window: its name and its size in percent.
    pub fn to_text(&self) -> String {
        self.iter()
            .map(|(window, percent)| format!("{window} {percent}\n"))
            .collect()
    }

    /// Reads what [`Self::to_text`] writes. Leaves out what it cannot read.
    pub fn from_text(text: &str) -> Self {
        let mut sizes = Self::default();
        for line in text.lines() {
            if let Some((window, percent)) = line.trim().rsplit_once(' ')
                && let Ok(percent) = percent.parse()
            {
                sizes.set(window.trim(), Some(percent));
            }
        }
        sizes
    }

    /// The sizes in the settings folder.
    pub fn saved() -> Self {
        crate::settings_dir()
            .and_then(|dir| std::fs::read_to_string(dir.join(FILE)).ok())
            .map_or_else(Self::default, |text| Self::from_text(&text))
    }

    pub fn save(&self) -> std::io::Result<()> {
        let Some(dir) = crate::settings_dir() else {
            return Ok(());
        };
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join(FILE), self.to_text())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_keeps_its_own_size() {
        let mut sizes = WindowSizes::default();
        assert_eq!(sizes.get("LogWindow"), None);
        assert!(sizes.set("LogWindow", Some(85)));
        assert!(!sizes.set("LogWindow", Some(85)), "the same again");
        assert!(sizes.set("openhero_inventory", Some(900)));
        assert_eq!(sizes.get("LogWindow"), Some(0.85));
        assert_eq!(sizes.get("openhero_inventory"), Some(2.0));
        let text = sizes.to_text();
        assert_eq!(text, "LogWindow 85\nopenhero_inventory 200\n");
        assert_eq!(WindowSizes::from_text(&text), sizes);
        assert!(sizes.set("LogWindow", None));
        assert!(!sizes.set("LogWindow", None));
        assert_eq!(sizes.len(), 1);
    }

    #[test]
    fn a_broken_line_is_left_out() {
        let sizes = WindowSizes::from_text("LogWindow\nShipWindow x\n\nWorldMap 120\nCrew 3\n");
        let kept: Vec<_> = sizes.iter().collect();
        assert_eq!(kept, [("Crew", 50), ("WorldMap", 120)]);
    }
}
