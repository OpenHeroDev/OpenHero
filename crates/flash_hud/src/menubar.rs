//! Configurable top menubar layout and custom OpenHero menu items.

/// One of the seven top-level pulldown icons in SWTOR's `as.Menubar`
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

/// A built-in SWTOR menubar entry or a custom OpenHero menubar entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MenuItemDef {
    pub id: &'static str,
    pub label: &'static str,
    pub default_category: MenubarCategory,
    pub is_custom: bool,
    /// Constant name on `as.UI.Window.MenuBar.MenuBarConstants` for built-in items.
    pub const_name: Option<&'static str>,
}

const fn builtin(
    id: &'static str,
    label: &'static str,
    default_category: MenubarCategory,
    const_name: &'static str,
) -> MenuItemDef {
    MenuItemDef {
        id,
        label,
        default_category,
        is_custom: false,
        const_name: Some(const_name),
    }
}

const fn custom(
    id: &'static str,
    label: &'static str,
    default_category: MenubarCategory,
) -> MenuItemDef {
    MenuItemDef {
        id,
        label,
        default_category,
        is_custom: true,
        const_name: None,
    }
}

/// Every known menubar entry (SWTOR built-ins plus custom OpenHero items).
pub const ALL_MENU_ITEMS: &[MenuItemDef] = &[
    // Character
    builtin(
        "character_sheet",
        "Character Sheet",
        MenubarCategory::Character,
        "CONST_PULLDOWN_ENTRY_CHARACTERSHEET",
    ),
    builtin(
        "inventory",
        "Inventory",
        MenubarCategory::Character,
        "CONST_PULLDOWN_ENTRY_INVENTORY",
    ),
    builtin(
        "abilities",
        "Abilities",
        MenubarCategory::Character,
        "CONST_PULLDOWN_ENTRY_ABILITIES",
    ),
    builtin(
        "disciplines",
        "Disciplines",
        MenubarCategory::Character,
        "CONST_PULLDOWN_ENTRY_DISCIPLINES",
    ),
    builtin(
        "legacy",
        "Legacy",
        MenubarCategory::Character,
        "CONST_PULLDOWN_ENTRY_LEGACY",
    ),
    builtin(
        "rewards",
        "Rewards",
        MenubarCategory::Character,
        "CONST_PULLDOWN_ENTRY_REWARDS",
    ),
    // Content
    builtin(
        "activities",
        "Activities",
        MenubarCategory::Content,
        "CONST_PULLDOWN_ENTRY_ACTIVITIES",
    ),
    builtin(
        "chapters",
        "Chapters",
        MenubarCategory::Content,
        "CONST_PULLDOWN_ENTRY_CHAPTERS",
    ),
    builtin(
        "mission_log",
        "Mission Log",
        MenubarCategory::Content,
        "CONST_PULLDOWN_ENTRY_MISSIONLOG",
    ),
    builtin(
        "alliance",
        "Alliance",
        MenubarCategory::Content,
        "CONST_PULLDOWN_ENTRY_ALLIANCE",
    ),
    builtin(
        "strongholds",
        "Strongholds",
        MenubarCategory::Content,
        "CONST_PULLDOWN_ENTRY_STRONGHOLDS",
    ),
    builtin(
        "crew_skills",
        "Crew Skills",
        MenubarCategory::Content,
        "CONST_PULLDOWN_ENTRY_CREWSKILLS",
    ),
    // Exploration
    builtin(
        "galaxy_map",
        "Galaxy Map",
        MenubarCategory::Exploration,
        "CONST_PULLDOWN_ENTRY_GALAXYMAP",
    ),
    builtin(
        "ship",
        "Ship",
        MenubarCategory::Exploration,
        "CONST_PULLDOWN_ENTRY_SHIP",
    ),
    builtin(
        "hangar",
        "Hangar",
        MenubarCategory::Exploration,
        "CONST_PULLDOWN_ENTRY_HANGAR",
    ),
    builtin(
        "world_map",
        "World Map",
        MenubarCategory::Exploration,
        "CONST_PULLDOWN_ENTRY_WORLDMAP",
    ),
    builtin(
        "codex",
        "Codex",
        MenubarCategory::Exploration,
        "CONST_PULLDOWN_ENTRY_CODEX",
    ),
    // Social
    builtin(
        "social",
        "Social",
        MenubarCategory::Social,
        "CONST_PULLDOWN_ENTRY_SOCIAL",
    ),
    builtin(
        "friends",
        "Friends",
        MenubarCategory::Social,
        "CONST_PULLDOWN_ENTRY_FRIENDS",
    ),
    builtin(
        "guild",
        "Guild",
        MenubarCategory::Social,
        "CONST_PULLDOWN_ENTRY_GUILD",
    ),
    builtin(
        "emotes",
        "Emotes",
        MenubarCategory::Social,
        "CONST_PULLDOWN_ENTRY_EMOTES",
    ),
    // Options
    builtin(
        "preferences",
        "Preferences",
        MenubarCategory::Options,
        "CONST_PULLDOWN_ENTRY_PREFERENCES",
    ),
    builtin(
        "customer_service",
        "Customer Service",
        MenubarCategory::Options,
        "CONST_PULLDOWN_ENTRY_CUSTOMERSERVICE",
    ),
    builtin(
        "tutorials",
        "Tutorials",
        MenubarCategory::Options,
        "CONST_PULLDOWN_ENTRY_TUTORIALS",
    ),
    builtin(
        "interface_editor",
        "Interface Editor",
        MenubarCategory::Options,
        "CONST_PULLDOWN_ENTRY_INTERFACE_EDITOR",
    ),
    builtin(
        "logout",
        "Log Out",
        MenubarCategory::Options,
        "CONST_PULLDOWN_ENTRY_LOGOUT",
    ),
    // Cartel
    builtin(
        "cartel_market",
        "Cartel Market",
        MenubarCategory::Cartel,
        "CONST_PULLDOWN_ENTRY_CARTELMARKET",
    ),
    builtin(
        "collections",
        "Collections",
        MenubarCategory::Cartel,
        "CONST_PULLDOWN_ENTRY_COLLECTIONS",
    ),
    builtin(
        "pack_explorer",
        "Pack Explorer",
        MenubarCategory::Cartel,
        "CONST_PULLDOWN_ENTRY_PACKEXPLORER",
    ),
    // Custom OpenHero items
    custom(
        "openhero_creator",
        "Character Creator",
        MenubarCategory::Character,
    ),
    custom(
        "openhero_wardrobe",
        "Wardrobe",
        MenubarCategory::Character,
    ),
    custom("openhero_spawner", "Spawn an Enemy", MenubarCategory::Debug),
    custom(
        "openhero_remove_enemies",
        "Remove All Enemies",
        MenubarCategory::Debug,
    ),
    custom("openhero_map_picker", "Map Picker", MenubarCategory::Debug),
    custom(
        "openhero_test_area",
        "Bounty Hunter Ship",
        MenubarCategory::Debug,
    ),
    custom(
        "openhero_reset_quests",
        "Reset All Quests",
        MenubarCategory::Debug,
    ),
];

pub fn find_item(id: &str) -> Option<&'static MenuItemDef> {
    ALL_MENU_ITEMS.iter().find(|item| item.id == id)
}

/// Which top-bar icons are shown and which items live in each dropdown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenubarConfig {
    pub enabled: [bool; 7],
    pub items: [Vec<String>; 7],
}

impl Default for MenubarConfig {
    fn default() -> Self {
        let mut items: [Vec<String>; 7] = Default::default();
        for def in ALL_MENU_ITEMS {
            items[def.default_category as usize].push(def.id.to_string());
        }
        Self {
            enabled: [true; 7],
            items,
        }
    }
}

impl MenubarConfig {
    /// Items that are not currently placed in any category's dropdown.
    pub fn unplaced_items(&self) -> Vec<&'static MenuItemDef> {
        ALL_MENU_ITEMS
            .iter()
            .filter(|def| {
                !self
                    .items
                    .iter()
                    .any(|list| list.iter().any(|id| id == def.id))
            })
            .collect()
    }

    /// Move `item_id` to `target` category (at `index`, or at the end if `None`).
    pub fn move_item(&mut self, item_id: &str, target: MenubarCategory, index: Option<usize>) {
        if find_item(item_id).is_none() {
            return;
        }
        for list in &mut self.items {
            list.retain(|id| id != item_id);
        }
        let dest = &mut self.items[target as usize];
        let pos = index.unwrap_or(dest.len()).min(dest.len());
        dest.insert(pos, item_id.to_string());
    }

    /// Remove `item_id` from all dropdowns (hides it without deleting its definition).
    pub fn hide_item(&mut self, item_id: &str) {
        for list in &mut self.items {
            list.retain(|id| id != item_id);
        }
    }

    pub fn to_text(&self) -> String {
        let mut out = String::from("version 2\n");
        for cat in MenubarCategory::ALL {
            let i = cat as usize;
            out.push_str(&format!(
                "category {} {}\n",
                cat.key(),
                u8::from(self.enabled[i])
            ));
            for id in &self.items[i] {
                out.push_str(&format!("item {} {id}\n", cat.key()));
            }
        }
        for def in self.unplaced_items() {
            out.push_str(&format!("hidden {}\n", def.id));
        }
        out
    }

    pub fn from_text(text: &str) -> Self {
        let mut out = Self {
            enabled: [true; 7],
            items: Default::default(),
        };
        let mut saw_any = false;
        let mut saw_debug = false;
        let mut version = 1u32;
        let mut hidden = std::collections::HashSet::new();
        for line in text.lines() {
            let mut words = line.split_whitespace();
            match (words.next(), words.next(), words.next()) {
                (Some("version"), Some(v), _) => {
                    if let Ok(parsed) = v.parse::<u32>() {
                        version = parsed;
                    }
                }
                (Some("hidden"), Some(id), _) => {
                    if find_item(id).is_some() {
                        hidden.insert(id.to_string());
                        saw_any = true;
                    }
                }
                (Some("category"), Some(key), Some(val)) => {
                    if let Some(cat) = MenubarCategory::from_key(key) {
                        out.enabled[cat as usize] = val == "1" || val == "true";
                        saw_any = true;
                        if cat == MenubarCategory::Debug {
                            saw_debug = true;
                        }
                    }
                }
                (Some("item"), Some(key), Some(id)) => {
                    if let Some(cat) = MenubarCategory::from_key(key)
                        && find_item(id).is_some()
                    {
                        out.move_item(id, cat, None);
                        saw_any = true;
                        if cat == MenubarCategory::Debug {
                            saw_debug = true;
                        }
                    }
                }
                _ => {}
            }
        }
        if !saw_any {
            return Self::default();
        }
        if version >= 2 {
            // Any known item that is neither placed nor explicitly hidden was
            // added after this file was saved, so place it in its default category.
            for def in ALL_MENU_ITEMS {
                let placed = out
                    .items
                    .iter()
                    .any(|list| list.iter().any(|id| id == def.id));
                if !placed && !hidden.contains(def.id) {
                    out.move_item(def.id, def.default_category, None);
                }
            }
        } else if !saw_debug {
            // Migrate older 6-category configs so the new Debug dropdown gets its defaults.
            for def in ALL_MENU_ITEMS {
                if def.default_category == MenubarCategory::Debug {
                    out.move_item(def.id, MenubarCategory::Debug, None);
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
        cfg.enabled[MenubarCategory::Cartel as usize] = false;
        cfg.move_item("collections", MenubarCategory::Character, Some(0));
        cfg.hide_item("pack_explorer");
        let parsed = MenubarConfig::from_text(&cfg.to_text());
        assert_eq!(cfg, parsed);
        assert!(!parsed.enabled[MenubarCategory::Cartel as usize]);
        assert_eq!(
            parsed.items[MenubarCategory::Character as usize][0],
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
            parsed.items[MenubarCategory::Debug as usize]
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
}
