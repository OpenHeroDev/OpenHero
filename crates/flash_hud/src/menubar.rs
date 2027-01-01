//! Configurable top menubar layout and custom OpenHero menu items.

use std::collections::{BTreeMap, HashSet};
use std::sync::{OnceLock, RwLock};

/// One of the seven built-in top-level pulldown icons in SWTOR's `as.Menubar`
/// (the six built-in categories plus OpenHero's injected `Debug` category).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MenubarCategory {
    Character = 0,
    Content = 1,
    Exploration = 2,
    Social = 3,
    Options = 4,
    Cartel = 5,
    Debug = 6,
}

impl MenubarCategory {
    pub const ALL: [Self; 7] = [
        Self::Character,
        Self::Content,
        Self::Exploration,
        Self::Social,
        Self::Options,
        Self::Cartel,
        Self::Debug,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::Character => "character",
            Self::Content => "content",
            Self::Exploration => "exploration",
            Self::Social => "social",
            Self::Options => "options",
            Self::Cartel => "cartel",
            Self::Debug => "debug",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.key() == key)
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Character => "Character",
            Self::Content => "Content",
            Self::Exploration => "Exploration",
            Self::Social => "Social",
            Self::Options => "Options",
            Self::Cartel => "Cartel Market",
            Self::Debug => "Debug",
        }
    }

    /// Field name on `as.Menubar` for this category's `MenuBarPulldown`.
    pub fn as2_field(self) -> &'static str {
        match self {
            Self::Character => "m_pulldownCharacter",
            Self::Content => "m_pulldownContent",
            Self::Exploration => "m_pulldownExploration",
            Self::Social => "m_pulldownSocial",
            Self::Options => "m_pulldownOptions",
            Self::Cartel => "m_pulldownCartel",
            Self::Debug => "m_pulldownDebug",
        }
    }

    /// Original `onChange` handler method name on `as.Menubar`.
    pub fn as2_select_handler(self) -> &'static str {
        match self {
            Self::Character => "onCharacterPulldownSelect",
            Self::Content => "onContentPulldownSelect",
            Self::Exploration => "onExplorationPulldownSelect",
            Self::Social => "onSocialPulldownSelect",
            Self::Options => "onOptionsPulldownSelect",
            Self::Cartel => "onCartelPulldownSelect",
            Self::Debug => "onDebugPulldownSelect",
        }
    }
}

/// Definition of a top-level menubar category (built-in or custom).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenubarCategoryDef {
    pub key: String,
    pub display_name: String,
    /// Field name on `as.Menubar` for this category's `MenuBarPulldown`.
    pub as2_field: String,
    /// `onChange` handler method name on `as.Menubar`.
    pub as2_select_handler: String,
    pub is_custom: bool,
}

/// A built-in SWTOR menubar entry or a custom OpenHero menubar entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuItemDef {
    pub id: String,
    pub label: String,
    pub default_category: String,
    pub is_custom: bool,
    /// Constant name on `as.UI.Window.MenuBar.MenuBarConstants` for built-in items.
    pub const_name: Option<String>,
}

fn builtin_item(
    id: &str,
    label: &str,
    default_category: MenubarCategory,
    const_name: &str,
) -> MenuItemDef {
    MenuItemDef {
        id: id.to_string(),
        label: label.to_string(),
        default_category: default_category.key().to_string(),
        is_custom: false,
        const_name: Some(const_name.to_string()),
    }
}

fn custom_item(id: &str, label: &str, default_category: MenubarCategory) -> MenuItemDef {
    MenuItemDef {
        id: id.to_string(),
        label: label.to_string(),
        default_category: default_category.key().to_string(),
        is_custom: true,
        const_name: None,
    }
}

/// Dynamic registry of menubar categories and items.
///
/// Pre-populated with all built-in SWTOR categories/items plus OpenHero's
/// default custom entries; mods and custom menus can register additional
/// categories or items at runtime.
#[derive(Debug, Clone)]
pub struct MenubarRegistry {
    categories: Vec<MenubarCategoryDef>,
    items: Vec<MenuItemDef>,
}

impl Default for MenubarRegistry {
    fn default() -> Self {
        Self::with_defaults()
    }
}

impl MenubarRegistry {
    /// Global shared menubar registry initialized with built-in defaults.
    pub fn global() -> &'static RwLock<Self> {
        static REGISTRY: OnceLock<RwLock<MenubarRegistry>> = OnceLock::new();
        REGISTRY.get_or_init(|| RwLock::new(MenubarRegistry::with_defaults()))
    }

    /// Build a registry pre-populated with all built-in categories and items.
    pub fn with_defaults() -> Self {
        let categories = MenubarCategory::ALL
            .into_iter()
            .map(|c| MenubarCategoryDef {
                key: c.key().to_string(),
                display_name: c.display_name().to_string(),
                as2_field: c.as2_field().to_string(),
                as2_select_handler: c.as2_select_handler().to_string(),
                is_custom: c == MenubarCategory::Debug,
            })
            .collect();

        let items = vec![
            // Character
            builtin_item(
                "character_sheet",
                "Character Sheet",
                MenubarCategory::Character,
                "CONST_PULLDOWN_ENTRY_CHARACTERSHEET",
            ),
            builtin_item(
                "inventory",
                "Inventory",
                MenubarCategory::Character,
                "CONST_PULLDOWN_ENTRY_INVENTORY",
            ),
            builtin_item(
                "abilities",
                "Abilities",
                MenubarCategory::Character,
                "CONST_PULLDOWN_ENTRY_ABILITIES",
            ),
            builtin_item(
                "disciplines",
                "Disciplines",
                MenubarCategory::Character,
                "CONST_PULLDOWN_ENTRY_DISCIPLINES",
            ),
            builtin_item(
                "legacy",
                "Legacy",
                MenubarCategory::Character,
                "CONST_PULLDOWN_ENTRY_LEGACY",
            ),
            builtin_item(
                "rewards",
                "Rewards",
                MenubarCategory::Character,
                "CONST_PULLDOWN_ENTRY_REWARDS",
            ),
            // Content
            builtin_item(
                "activities",
                "Activities",
                MenubarCategory::Content,
                "CONST_PULLDOWN_ENTRY_ACTIVITIES",
            ),
            builtin_item(
                "chapters",
                "Chapters",
                MenubarCategory::Content,
                "CONST_PULLDOWN_ENTRY_CHAPTERS",
            ),
            builtin_item(
                "mission_log",
                "Mission Log",
                MenubarCategory::Content,
                "CONST_PULLDOWN_ENTRY_MISSIONLOG",
            ),
            builtin_item(
                "alliance",
                "Alliance",
                MenubarCategory::Content,
                "CONST_PULLDOWN_ENTRY_ALLIANCE",
            ),
            builtin_item(
                "strongholds",
                "Strongholds",
                MenubarCategory::Content,
                "CONST_PULLDOWN_ENTRY_STRONGHOLDS",
            ),
            builtin_item(
                "crew_skills",
                "Crew Skills",
                MenubarCategory::Content,
                "CONST_PULLDOWN_ENTRY_CREWSKILLS",
            ),
            // Exploration
            builtin_item(
                "galaxy_map",
                "Galaxy Map",
                MenubarCategory::Exploration,
                "CONST_PULLDOWN_ENTRY_GALAXYMAP",
            ),
            builtin_item(
                "ship",
                "Ship",
                MenubarCategory::Exploration,
                "CONST_PULLDOWN_ENTRY_SHIP",
            ),
            builtin_item(
                "hangar",
                "Hangar",
                MenubarCategory::Exploration,
                "CONST_PULLDOWN_ENTRY_HANGAR",
            ),
            builtin_item(
                "world_map",
                "World Map",
                MenubarCategory::Exploration,
                "CONST_PULLDOWN_ENTRY_WORLDMAP",
            ),
            builtin_item(
                "codex",
                "Codex",
                MenubarCategory::Exploration,
                "CONST_PULLDOWN_ENTRY_CODEX",
            ),
            // Social
            builtin_item(
                "social",
                "Social",
                MenubarCategory::Social,
                "CONST_PULLDOWN_ENTRY_SOCIAL",
            ),
            builtin_item(
                "friends",
                "Friends",
                MenubarCategory::Social,
                "CONST_PULLDOWN_ENTRY_FRIENDS",
            ),
            builtin_item(
                "guild",
                "Guild",
                MenubarCategory::Social,
                "CONST_PULLDOWN_ENTRY_GUILD",
            ),
            builtin_item(
                "emotes",
                "Emotes",
                MenubarCategory::Social,
                "CONST_PULLDOWN_ENTRY_EMOTES",
            ),
            // Options
            builtin_item(
                "preferences",
                "Preferences",
                MenubarCategory::Options,
                "CONST_PULLDOWN_ENTRY_PREFERENCES",
            ),
            builtin_item(
                "customer_service",
                "Customer Service",
                MenubarCategory::Options,
                "CONST_PULLDOWN_ENTRY_CUSTOMERSERVICE",
            ),
            builtin_item(
                "tutorials",
                "Tutorials",
                MenubarCategory::Options,
                "CONST_PULLDOWN_ENTRY_TUTORIALS",
            ),
            builtin_item(
                "interface_editor",
                "Interface Editor",
                MenubarCategory::Options,
                "CONST_PULLDOWN_ENTRY_INTERFACE_EDITOR",
            ),
            builtin_item(
                "logout",
                "Exit to Main Menu",
                MenubarCategory::Options,
                "CONST_PULLDOWN_ENTRY_LOGOUT",
            ),
            // Cartel
            builtin_item(
                "cartel_market",
                "Cartel Market",
                MenubarCategory::Cartel,
                "CONST_PULLDOWN_ENTRY_CARTELMARKET",
            ),
            builtin_item(
                "collections",
                "Collections",
                MenubarCategory::Cartel,
                "CONST_PULLDOWN_ENTRY_COLLECTIONS",
            ),
            builtin_item(
                "pack_explorer",
                "Pack Explorer",
                MenubarCategory::Cartel,
                "CONST_PULLDOWN_ENTRY_PACKEXPLORER",
            ),
            // Custom OpenHero items
            custom_item(
                "openhero_creator",
                "Character Creator",
                MenubarCategory::Character,
            ),
            custom_item("openhero_wardrobe", "Wardrobe", MenubarCategory::Character),
            custom_item("openhero_spawner", "Spawn an Enemy", MenubarCategory::Debug),
            custom_item(
                "openhero_remove_enemies",
                "Remove All Enemies",
                MenubarCategory::Debug,
            ),
            custom_item("openhero_map_picker", "Map Picker", MenubarCategory::Debug),
            custom_item(
                "openhero_test_area",
                "Bounty Hunter Ship",
                MenubarCategory::Debug,
            ),
            custom_item(
                "openhero_reset_quests",
                "Reset All Quests",
                MenubarCategory::Debug,
            ),
            custom_item(
                "openhero_restart_esseles",
                "Restart The Esseles",
                MenubarCategory::Debug,
            ),
            custom_item(
                "openhero_restart_black_talon",
                "Restart The Black Talon",
                MenubarCategory::Debug,
            ),
            custom_item(
                "openhero_restart_assault_on_tython",
                "Restart Assault on Tython",
                MenubarCategory::Debug,
            ),
            custom_item(
                "openhero_start_fallen_empire",
                "Start Fallen Empire (Level 60)",
                MenubarCategory::Debug,
            ),
            custom_item(
                "openhero_wipe_flashpoints",
                "Wipe Flashpoint Progress",
                MenubarCategory::Debug,
            ),
        ];

        Self { categories, items }
    }

    pub fn categories(&self) -> &[MenubarCategoryDef] {
        &self.categories
    }

    pub fn items(&self) -> &[MenuItemDef] {
        &self.items
    }

    pub fn find_category(&self, key: &str) -> Option<&MenubarCategoryDef> {
        self.categories.iter().find(|c| c.key == key)
    }

    pub fn find_item(&self, id: &str) -> Option<&MenuItemDef> {
        self.items.iter().find(|i| i.id == id)
    }

    /// Register a new category if `def.key` is not already present; otherwise
    /// updates its metadata.
    pub fn register_category(&mut self, def: MenubarCategoryDef) {
        if let Some(existing) = self.categories.iter_mut().find(|c| c.key == def.key) {
            *existing = def;
        } else {
            self.categories.push(def);
        }
    }

    /// Register a new menu item if `def.id` is not already present; otherwise
    /// updates its metadata.
    pub fn register_item(&mut self, def: MenuItemDef) {
        if let Some(existing) = self.items.iter_mut().find(|i| i.id == def.id) {
            *existing = def;
        } else {
            self.items.push(def);
        }
    }
}

/// Register a custom item in the global [`MenubarRegistry`].
pub fn register_custom_item(id: &str, label: &str, default_category: &str) {
    if let Ok(mut reg) = MenubarRegistry::global().write() {
        reg.register_item(MenuItemDef {
            id: id.to_string(),
            label: label.to_string(),
            default_category: default_category.to_string(),
            is_custom: true,
            const_name: None,
        });
    }
}

/// Look up a menu item by ID in the global [`MenubarRegistry`].
pub fn find_item(id: &str) -> Option<MenuItemDef> {
    MenubarRegistry::global()
        .read()
        .ok()
        .and_then(|reg| reg.find_item(id).cloned())
}

/// Which top-bar icons are shown and which items live in each dropdown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenubarConfig {
    pub enabled: BTreeMap<String, bool>,
    pub items: BTreeMap<String, Vec<String>>,
}

impl Default for MenubarConfig {
    fn default() -> Self {
        match MenubarRegistry::global().read() {
            Ok(reg) => Self::default_from_registry(&reg),
            Err(_) => Self::default_from_registry(&MenubarRegistry::with_defaults()),
        }
    }
}

impl MenubarConfig {
    /// Build a default configuration placing every registered item into its
    /// `default_category` and enabling every registered category.
    pub fn default_from_registry(reg: &MenubarRegistry) -> Self {
        let mut enabled = BTreeMap::new();
        let mut items: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for cat in reg.categories() {
            enabled.insert(cat.key.clone(), true);
            items.entry(cat.key.clone()).or_default();
        }
        for def in reg.items() {
            items
                .entry(def.default_category.clone())
                .or_default()
                .push(def.id.clone());
        }
        Self { enabled, items }
    }

    pub fn is_enabled(&self, category_key: &str) -> bool {
        self.enabled.get(category_key).copied().unwrap_or(true)
    }

    pub fn set_enabled(&mut self, category_key: &str, value: bool) {
        self.enabled.insert(category_key.to_string(), value);
    }

    pub fn category_items(&self, category_key: &str) -> &[String] {
        self.items
            .get(category_key)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Items from `reg` that are not currently placed in any category's dropdown.
    pub fn unplaced_items_in<'a>(&self, reg: &'a MenubarRegistry) -> Vec<&'a MenuItemDef> {
        reg.items()
            .iter()
            .filter(|def| {
                !self
                    .items
                    .values()
                    .any(|list| list.iter().any(|id| id == &def.id))
            })
            .collect()
    }

    /// Items from the global registry that are not currently placed in any dropdown.
    pub fn unplaced_items(&self) -> Vec<MenuItemDef> {
        let Ok(reg) = MenubarRegistry::global().read() else {
            return Vec::new();
        };
        self.unplaced_items_in(&reg).into_iter().cloned().collect()
    }

    /// Move `item_id` to `target_category` (at `index`, or at the end if `None`),
    /// validating against `reg`.
    pub fn move_item_in(
        &mut self,
        reg: &MenubarRegistry,
        item_id: &str,
        target_category: &str,
        index: Option<usize>,
    ) {
        if reg.find_item(item_id).is_none() || reg.find_category(target_category).is_none() {
            return;
        }
        for list in self.items.values_mut() {
            list.retain(|id| id != item_id);
        }
        let dest = self.items.entry(target_category.to_string()).or_default();
        let pos = index.unwrap_or(dest.len()).min(dest.len());
        dest.insert(pos, item_id.to_string());
    }

    /// Move `item_id` to `target_category` (at `index`, or at the end if `None`),
    /// validating against the global [`MenubarRegistry`].
    pub fn move_item(&mut self, item_id: &str, target_category: &str, index: Option<usize>) {
        if let Ok(reg) = MenubarRegistry::global().read() {
            self.move_item_in(&reg, item_id, target_category, index);
        }
    }

    /// Remove `item_id` from all dropdowns (hides it without deleting its definition).
    pub fn hide_item(&mut self, item_id: &str) {
        for list in self.items.values_mut() {
            list.retain(|id| id != item_id);
        }
    }

    pub fn to_text(&self) -> String {
        let Ok(reg) = MenubarRegistry::global().read() else {
            return String::from("version 2\n");
        };
        self.to_text_in(&reg)
    }

    pub fn to_text_in(&self, reg: &MenubarRegistry) -> String {
        let mut out = String::from("version 2\n");
        for cat in reg.categories() {
            out.push_str(&format!(
                "category {} {}\n",
                cat.key,
                u8::from(self.is_enabled(&cat.key))
            ));
            for id in self.category_items(&cat.key) {
                out.push_str(&format!("item {} {id}\n", cat.key));
            }
        }
        for def in self.unplaced_items_in(reg) {
            out.push_str(&format!("hidden {}\n", def.id));
        }
        out
    }

    pub fn from_text(text: &str) -> Self {
        match MenubarRegistry::global().read() {
            Ok(reg) => Self::from_text_in(text, &reg),
            Err(_) => Self::from_text_in(text, &MenubarRegistry::with_defaults()),
        }
    }

    pub fn from_text_in(text: &str, reg: &MenubarRegistry) -> Self {
        let mut enabled = BTreeMap::new();
        let mut items: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for cat in reg.categories() {
            enabled.insert(cat.key.clone(), true);
            items.entry(cat.key.clone()).or_default();
        }
        let mut out = Self { enabled, items };
        let mut saw_any = false;
        let mut saw_debug = false;
        let mut version = 1u32;
        let mut hidden = HashSet::new();
        for line in text.lines() {
            let mut words = line.split_whitespace();
            match (words.next(), words.next(), words.next()) {
                (Some("version"), Some(v), _) => {
                    if let Ok(parsed) = v.parse::<u32>() {
                        version = parsed;
                    }
                }
                (Some("hidden"), Some(id), _) => {
                    if reg.find_item(id).is_some() {
                        hidden.insert(id.to_string());
                        saw_any = true;
                    }
                }
                (Some("category"), Some(key), Some(val)) => {
                    if reg.find_category(key).is_some() {
                        out.set_enabled(key, val == "1" || val == "true");
                        saw_any = true;
                        if key == MenubarCategory::Debug.key() {
                            saw_debug = true;
                        }
                    }
                }
                (Some("item"), Some(key), Some(id))
                    if reg.find_category(key).is_some() && reg.find_item(id).is_some() =>
                {
                    out.move_item_in(reg, id, key, None);
                    saw_any = true;
                    if key == MenubarCategory::Debug.key() {
                        saw_debug = true;
                    }
                }
                _ => {}
            }
        }
        if !saw_any {
            return Self::default_from_registry(reg);
        }
        if version >= 2 {
            // Any known item that is neither placed nor explicitly hidden was
            // added after this file was saved, so place it in its default category.
            for def in reg.items() {
                let placed = out
                    .items
                    .values()
                    .any(|list| list.iter().any(|id| id == &def.id));
                if !placed && !hidden.contains(&def.id) {
                    out.move_item_in(reg, &def.id, &def.default_category, None);
                }
            }
        } else if !saw_debug {
            // Migrate older 6-category configs so the new Debug dropdown gets its defaults.
            let debug_key = MenubarCategory::Debug.key();
            for def in reg.items() {
                if def.default_category == debug_key {
                    out.move_item_in(reg, &def.id, debug_key, None);
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_config() {
        let mut cfg = MenubarConfig::default();
        cfg.set_enabled(MenubarCategory::Cartel.key(), false);
        cfg.move_item("collections", MenubarCategory::Character.key(), Some(0));
        cfg.hide_item("pack_explorer");
        let parsed = MenubarConfig::from_text(&cfg.to_text());
        assert_eq!(cfg, parsed);
        assert!(!parsed.is_enabled(MenubarCategory::Cartel.key()));
        assert_eq!(
            parsed.category_items(MenubarCategory::Character.key())[0],
            "collections"
        );
        assert!(
            parsed
                .unplaced_items()
                .iter()
                .any(|d| d.id == "pack_explorer")
        );
    }

    #[test]
    fn v2_config_places_new_items_and_keeps_hidden_items_hidden() {
        let mut cfg = MenubarConfig::default();
        cfg.hide_item("pack_explorer");
        // Simulate a v2 file saved before `openhero_map_picker` existed by
        // removing its `item` line without adding a `hidden` line for it.
        let saved: String = cfg
            .to_text()
            .lines()
            .filter(|line| *line != "item debug openhero_map_picker")
            .map(|line| format!("{line}\n"))
            .collect();
        let parsed = MenubarConfig::from_text(&saved);
        assert!(
            parsed
                .category_items(MenubarCategory::Debug.key())
                .iter()
                .any(|id| id == "openhero_map_picker")
        );
        assert!(
            parsed
                .unplaced_items()
                .iter()
                .any(|d| d.id == "pack_explorer")
        );
    }

    #[test]
    fn custom_category_and_item_register_and_round_trip() {
        let mut reg = MenubarRegistry::with_defaults();
        reg.register_category(MenubarCategoryDef {
            key: "mods".to_string(),
            display_name: "Mods".to_string(),
            as2_field: "m_pulldownMods".to_string(),
            as2_select_handler: "onModsPulldownSelect".to_string(),
            is_custom: true,
        });
        reg.register_item(MenuItemDef {
            id: "mod_example".to_string(),
            label: "Example Mod".to_string(),
            default_category: "mods".to_string(),
            is_custom: true,
            const_name: None,
        });
        let cfg = MenubarConfig::default_from_registry(&reg);
        assert!(cfg.is_enabled("mods"));
        assert_eq!(cfg.category_items("mods"), &["mod_example".to_string()]);
        let parsed = MenubarConfig::from_text_in(&cfg.to_text_in(&reg), &reg);
        assert_eq!(cfg, parsed);
    }
}
