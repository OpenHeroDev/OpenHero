//! Production custom Flash menus (`openhero_mod_manager`, `openhero_wardrobe_preview`),
//! dynamic Escape menu buttons, and `PreferencesWindow` `OptionPageProvider` integration.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use bevy::prelude::*;
use flash_hud::Value;
use flash_hud::custom_menu::{
    ButtonSkin, CustomMenuEvent, CustomMenuEventKind, CustomMenuState, DividerStyle, LabelStyle,
    ListRow, MenuAnchor, MenuPatch, MenuSpec, Rect, WidgetSpec, WindowChrome,
};
use flash_hud::options::{
    CustomOptionDef, CustomOptionPage, OptionControlKind, OptionPageProvider,
    register_option_page_provider,
};

use super::Overlay;

pub(crate) const MOD_MANAGER_ID: &str = "openhero_mod_manager";
pub(crate) const WARDROBE_PREVIEW_ID: &str = "openhero_wardrobe_preview";

/// Registers built-in custom menubar entries and the `"OpenHero" / "Mods"`
/// `OptionPageProvider` in `flash_hud`'s global registries.
pub(crate) fn register_builtin_custom_menus() {
    flash_hud::menubar::register_custom_item(MOD_MANAGER_ID, "Mod Manager", "options");
    flash_hud::menubar::register_custom_item(
        WARDROBE_PREVIEW_ID,
        "Wardrobe Preview",
        "character",
    );
    register_option_page_provider(Arc::new(ModOptionsProvider::default()));
}

/// Example `OptionPageProvider` exposing mod settings under `"OpenHero" / "Mods"`
/// in `PreferencesWindow`.
#[derive(Debug)]
pub(crate) struct ModOptionsProvider {
    pub auto_apply: AtomicBool,
    pub sim_only_default: AtomicBool,
}

impl Default for ModOptionsProvider {
    fn default() -> Self {
        Self {
            auto_apply: AtomicBool::new(true),
            sim_only_default: AtomicBool::new(false),
        }
    }
}

impl OptionPageProvider for ModOptionsProvider {
    fn id_prefix(&self) -> &str {
        "openhero_mods_"
    }

    fn pages(&self) -> Vec<CustomOptionPage> {
        vec![CustomOptionPage {
            tab: "OpenHero".to_string(),
            page: "Mods".to_string(),
            options: vec![
                CustomOptionDef {
                    id: "openhero_mods_auto_apply".to_string(),
                    name: "Auto-Apply Active Mod Profile".to_string(),
                    tip: "Applies the selected mod profile automatically when the game loads."
                        .to_string(),
                    kind: OptionControlKind::Bool {
                        default_val: true,
                        current_val: self.auto_apply.load(Ordering::Relaxed),
                    },
                },
                CustomOptionDef {
                    id: "openhero_mods_sim_only_default".to_string(),
                    name: "Filter Mod Manager to Sim Mods".to_string(),
                    tip: "Starts the Mod Manager with the Sim mods only filter enabled."
                        .to_string(),
                    kind: OptionControlKind::Bool {
                        default_val: false,
                        current_val: self.sim_only_default.load(Ordering::Relaxed),
                    },
                },
            ],
        }]
    }

    fn on_option_change(&self, pre_change: bool, id: &str, value: &Value) -> bool {
        if pre_change {
            return true;
        }
        let enabled = match value {
            Value::Bool(b) => *b,
            Value::Number(n) => *n != 0.0,
            Value::String(s) => s == "true" || s == "1",
            _ => return false,
        };
        match id {
            "openhero_mods_auto_apply" => {
                self.auto_apply.store(enabled, Ordering::Relaxed);
                true
            }
            "openhero_mods_sim_only_default" => {
                self.sim_only_default.store(enabled, Ordering::Relaxed);
                true
            }
            _ => false,
        }
    }
}

/// One mod entry displayed in the Mod Manager list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ModEntry {
    pub id: String,
    pub name: String,
    pub author: String,
    pub profile: String,
    pub is_sim_mod: bool,
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum MenuEventOutcome {
    None,
    Patches(Vec<MenuPatch>),
    Close,
    Moved([f32; 2]),
}

/// State backing the `openhero_mod_manager` custom menu.
#[derive(Clone, Debug)]
pub(crate) struct ModManagerState {
    pub profiles: Vec<String>,
    pub selected_profile: usize,
    pub search_query: String,
    pub sim_only: bool,
    pub mods: Vec<ModEntry>,
    pub saved_position: Option<[f32; 2]>,
    pub apply_count: u32,
}

impl Default for ModManagerState {
    fn default() -> Self {
        Self {
            profiles: vec![
                "All Profiles".to_string(),
                "Combat Sim".to_string(),
                "Cosmetic".to_string(),
            ],
            selected_profile: 0,
            search_query: String::new(),
            sim_only: false,
            mods: vec![
                ModEntry {
                    id: "mod_wardrobe_plus".to_string(),
                    name: "Wardrobe Quick-Preview".to_string(),
                    author: "OpenHero".to_string(),
                    profile: "Cosmetic".to_string(),
                    is_sim_mod: false,
                    enabled: true,
                },
                ModEntry {
                    id: "mod_combat_parse".to_string(),
                    name: "Combat Log DPS Meter".to_string(),
                    author: "OpenHero".to_string(),
                    profile: "Combat Sim".to_string(),
                    is_sim_mod: true,
                    enabled: true,
                },
                ModEntry {
                    id: "mod_talent_presets".to_string(),
                    name: "Discipline Loadout Presets".to_string(),
                    author: "OpenHero".to_string(),
                    profile: "Combat Sim".to_string(),
                    is_sim_mod: true,
                    enabled: false,
                },
                ModEntry {
                    id: "mod_cinematic_cam".to_string(),
                    name: "Conversation Camera Tweaks".to_string(),
                    author: "Community".to_string(),
                    profile: "Cosmetic".to_string(),
                    is_sim_mod: false,
                    enabled: true,
                },
            ],
            saved_position: None,
            apply_count: 0,
        }
    }
}

impl ModManagerState {
    pub(crate) fn filtered_rows(&self) -> Vec<ListRow> {
        let query = self.search_query.trim().to_ascii_lowercase();
        let active_profile = self
            .profiles
            .get(self.selected_profile)
            .map(String::as_str)
            .unwrap_or("All Profiles");
        self.mods
            .iter()
            .filter(|m| {
                if self.sim_only && !m.is_sim_mod {
                    return false;
                }
                if active_profile != "All Profiles" && m.profile != active_profile {
                    return false;
                }
                if !query.is_empty()
                    && !m.name.to_ascii_lowercase().contains(&query)
                    && !m.id.to_ascii_lowercase().contains(&query)
                    && !m.author.to_ascii_lowercase().contains(&query)
                {
                    return false;
                }
                true
            })
            .map(|m| ListRow {
                id: m.id.clone(),
                label: if m.enabled {
                    format!("[ON] {}", m.name)
                } else {
                    format!("[OFF] {}", m.name)
                },
                sublabel: format!(
                    "{} • {}{}",
                    m.author,
                    m.profile,
                    if m.is_sim_mod { " • Sim" } else { "" }
                ),
                icon: String::new(),
                // `ListRow.enabled` maps to `MovieClip.enabled` via
                // `Button.prototype.setData`, so every row must remain
                // interactive (`true`) even when the mod itself is `[OFF]`.
                // The mod's active state is carried by `checked` and `label`.
                enabled: true,
                checked: m.enabled,
            })
            .collect()
    }

    pub(crate) fn spec(&self) -> MenuSpec {
        let anchor = match self.saved_position {
            Some([x, y]) => MenuAnchor::top_left(x, y),
            None => MenuAnchor::centered(0.0, 0.0),
        };
        MenuSpec {
            id: MOD_MANAGER_ID.to_string(),
            title: "MOD MANAGER".to_string(),
            chrome: WindowChrome::ModernWindow,
            size: [680.0, 520.0],
            anchor,
            draggable: true,
            modal: false,
            close_on_escape: true,
            cache_static_chrome: true,
            children: vec![
                WidgetSpec::Dropdown {
                    id: "profile_select".to_string(),
                    rect: Rect::new(24.0, 92.0, 224.0, 28.0),
                    items: self.profiles.clone(),
                    selected: self.selected_profile,
                },
                WidgetSpec::SearchBar {
                    id: "mod_search".to_string(),
                    rect: Rect::new(260.0, 92.0, 220.0, 28.0),
                    query: self.search_query.clone(),
                },
                WidgetSpec::Checkbox {
                    id: "only_sim_mods".to_string(),
                    rect: Rect::new(492.0, 92.0, 164.0, 28.0),
                    label: "Sim mods only".to_string(),
                    checked: self.sim_only,
                },
                WidgetSpec::Divider {
                    id: "top_rule".to_string(),
                    rect: Rect::new(20.0, 128.0, 640.0, 4.0),
                    style: DividerStyle::FadeBoth,
                },
                WidgetSpec::ScrollingList {
                    id: "mod_list".to_string(),
                    rect: Rect::new(24.0, 140.0, 632.0, 312.0),
                    rows: self.filtered_rows(),
                    item_renderer: "OldListItemRenderer".to_string(),
                },
                WidgetSpec::Button {
                    id: "btn_apply".to_string(),
                    rect: Rect::new(416.0, 466.0, 112.0, 32.0),
                    label: "APPLY".to_string(),
                    skin: ButtonSkin::NotchedPrimary,
                    sound: Some("play_gui_interface_buttonclick".to_string()),
                },
                WidgetSpec::Button {
                    id: "btn_close".to_string(),
                    rect: Rect::new(540.0, 466.0, 112.0, 32.0),
                    label: "CLOSE".to_string(),
                    skin: ButtonSkin::NotchedDefault,
                    sound: Some("play_gui_interface_buttonclick".to_string()),
                },
            ],
        }
    }

    pub(crate) fn handle_event(&mut self, ev: &CustomMenuEvent) -> MenuEventOutcome {
        if ev.kind == CustomMenuEventKind::Close || ev.widget_id == "chrome_close" {
            return MenuEventOutcome::Close;
        }
        if ev.kind == CustomMenuEventKind::Moved {
            if let Some(pos) = parse_moved_payload(&ev.payload) {
                self.saved_position = Some(pos);
                return MenuEventOutcome::Moved(pos);
            }
            return MenuEventOutcome::None;
        }
        match ev.widget_id.as_str() {
            "mod_search" => {
                if let Value::String(ref q) = ev.payload {
                    self.search_query = q.clone();
                }
                MenuEventOutcome::Patches(vec![MenuPatch::SetRows {
                    widget_id: "mod_list".to_string(),
                    rows: self.filtered_rows(),
                }])
            }
            "only_sim_mods" => {
                self.sim_only = match ev.payload {
                    Value::Bool(b) => b,
                    Value::Number(n) => n != 0.0,
                    _ => !self.sim_only,
                };
                MenuEventOutcome::Patches(vec![MenuPatch::SetRows {
                    widget_id: "mod_list".to_string(),
                    rows: self.filtered_rows(),
                }])
            }
            "profile_select" => {
                if let Some(idx) = parse_selected_index(&ev.payload, &self.profiles) {
                    self.selected_profile = idx;
                }
                MenuEventOutcome::Patches(vec![MenuPatch::SetRows {
                    widget_id: "mod_list".to_string(),
                    rows: self.filtered_rows(),
                }])
            }
            "mod_list" => {
                let target_id = match &ev.payload {
                    Value::String(s) => Some(s.clone()),
                    Value::Number(n) if *n >= 0.0 => {
                        self.filtered_rows().get(*n as usize).map(|r| r.id.clone())
                    }
                    Value::Object(map) => map
                        .get("id")
                        .and_then(|v| match v {
                            Value::String(s) => Some(s.clone()),
                            _ => None,
                        })
                        .or_else(|| {
                            map.get("index").and_then(|v| match v {
                                Value::Number(n) if *n >= 0.0 => {
                                    self.filtered_rows().get(*n as usize).map(|r| r.id.clone())
                                }
                                _ => None,
                            })
                        }),
                    _ => None,
                };
                if let Some(id) = target_id
                    && let Some(entry) = self.mods.iter_mut().find(|m| m.id == id)
                {
                    entry.enabled = !entry.enabled;
                    return MenuEventOutcome::Patches(vec![MenuPatch::SetRows {
                        widget_id: "mod_list".to_string(),
                        rows: self.filtered_rows(),
                    }]);
                }
                MenuEventOutcome::None
            }
            "btn_apply" => {
                self.apply_count += 1;
                MenuEventOutcome::Patches(vec![MenuPatch::SetRows {
                    widget_id: "mod_list".to_string(),
                    rows: self.filtered_rows(),
                }])
            }
            "btn_close" => MenuEventOutcome::Close,
            _ => MenuEventOutcome::None,
        }
    }
}

/// Wardrobe Quick-Preview custom menu (`openhero_wardrobe_preview`), proving
/// multi-window `DepthManager` z-ordering and live patching alongside Mod Manager.
#[derive(Clone, Debug)]
pub(crate) struct WardrobePreviewState {
    pub tabs: Vec<String>,
    pub active_tab: usize,
    pub search_query: String,
    pub selected_item: Option<String>,
    pub saved_position: Option<[f32; 2]>,
}

impl Default for WardrobePreviewState {
    fn default() -> Self {
        Self {
            tabs: vec![
                "Armor".to_string(),
                "Weapons".to_string(),
                "Dyes".to_string(),
            ],
            active_tab: 0,
            search_query: String::new(),
            selected_item: None,
            saved_position: None,
        }
    }
}

impl WardrobePreviewState {
    pub(crate) fn filtered_rows(&self) -> Vec<ListRow> {
        let catalog: &[(&str, &str, &str)] = match self.active_tab {
            0 => &[
                ("armor_revan", "Revan's Robes", "Chest • Adaptive"),
                ("armor_malgus", "Darth Malgus Armor", "Chest • Heavy"),
                ("armor_havoc", "Havoc Squad Plate", "Chest • Heavy"),
            ],
            1 => &[
                ("wpn_lightsaber", "Ziost Guardian's Lightsaber", "Mainhand"),
                ("wpn_blaster", "VL-10 ST Rifle", "Blaster Rifle"),
                ("wpn_dual", "Unstable Arbiter's Saber", "Mainhand"),
            ],
            _ => &[
                ("dye_black_black", "Black and Black Dye", "Primary/Secondary"),
                ("dye_white_gold", "White and Pale Gold Dye", "Primary/Secondary"),
                ("dye_crimson", "Deep Red and Black Dye", "Primary/Secondary"),
            ],
        };
        let q = self.search_query.trim().to_ascii_lowercase();
        catalog
            .iter()
            .filter(|(id, label, sub)| {
                q.is_empty()
                    || id.to_ascii_lowercase().contains(&q)
                    || label.to_ascii_lowercase().contains(&q)
                    || sub.to_ascii_lowercase().contains(&q)
            })
            .map(|(id, label, sub)| ListRow {
                id: (*id).to_string(),
                label: (*label).to_string(),
                sublabel: (*sub).to_string(),
                icon: String::new(),
                enabled: true,
                checked: self.selected_item.as_deref() == Some(*id),
            })
            .collect()
    }

    pub(crate) fn spec(&self) -> MenuSpec {
        let anchor = match self.saved_position {
            Some([x, y]) => MenuAnchor::top_left(x, y),
            None => MenuAnchor::centered(180.0, 20.0),
        };
        MenuSpec {
            id: WARDROBE_PREVIEW_ID.to_string(),
            title: "WARDROBE QUICK-PREVIEW".to_string(),
            chrome: WindowChrome::ModernSmallWindow,
            size: [460.0, 440.0],
            anchor,
            draggable: true,
            modal: false,
            close_on_escape: true,
            cache_static_chrome: true,
            children: vec![
                WidgetSpec::TabBar {
                    id: "preview_tabs".to_string(),
                    rect: Rect::new(20.0, 70.0, 420.0, 28.0),
                    tabs: self.tabs.clone(),
                    active: self.active_tab,
                },
                WidgetSpec::SearchBar {
                    id: "preview_search".to_string(),
                    rect: Rect::new(20.0, 106.0, 420.0, 28.0),
                    query: self.search_query.clone(),
                },
                WidgetSpec::ScrollingList {
                    id: "preview_list".to_string(),
                    rect: Rect::new(20.0, 142.0, 420.0, 216.0),
                    rows: self.filtered_rows(),
                    item_renderer: "OldListItemRenderer".to_string(),
                },
                WidgetSpec::Label {
                    id: "preview_status".to_string(),
                    rect: Rect::new(20.0, 366.0, 420.0, 22.0),
                    text: self
                        .selected_item
                        .as_deref()
                        .map_or_else(|| "Select an item to preview.".to_string(), |s| {
                            format!("Previewing: {s}")
                        }),
                    style: LabelStyle::BodySmall,
                },
                WidgetSpec::Button {
                    id: "btn_clear".to_string(),
                    rect: Rect::new(212.0, 394.0, 108.0, 32.0),
                    label: "CLEAR".to_string(),
                    skin: ButtonSkin::NotchedDefault,
                    sound: Some("play_gui_interface_buttonclick".to_string()),
                },
                WidgetSpec::Button {
                    id: "btn_close".to_string(),
                    rect: Rect::new(332.0, 394.0, 108.0, 32.0),
                    label: "CLOSE".to_string(),
                    skin: ButtonSkin::NotchedDefault,
                    sound: Some("play_gui_interface_buttonclick".to_string()),
                },
            ],
        }
    }

    pub(crate) fn handle_event(&mut self, ev: &CustomMenuEvent) -> MenuEventOutcome {
        if ev.kind == CustomMenuEventKind::Close || ev.widget_id == "chrome_close" {
            return MenuEventOutcome::Close;
        }
        if ev.kind == CustomMenuEventKind::Moved {
            if let Some(pos) = parse_moved_payload(&ev.payload) {
                self.saved_position = Some(pos);
                return MenuEventOutcome::Moved(pos);
            }
            return MenuEventOutcome::None;
        }
        match ev.widget_id.as_str() {
            "preview_tabs" => {
                if let Some(idx) = parse_selected_index(&ev.payload, &self.tabs) {
                    self.active_tab = idx;
                }
                MenuEventOutcome::Patches(vec![MenuPatch::SetRows {
                    widget_id: "preview_list".to_string(),
                    rows: self.filtered_rows(),
                }])
            }
            "preview_search" => {
                if let Value::String(ref q) = ev.payload {
                    self.search_query = q.clone();
                }
                MenuEventOutcome::Patches(vec![MenuPatch::SetRows {
                    widget_id: "preview_list".to_string(),
                    rows: self.filtered_rows(),
                }])
            }
            "preview_list" => {
                let picked = match &ev.payload {
                    Value::String(s) => Some(s.clone()),
                    Value::Number(n) if *n >= 0.0 => {
                        self.filtered_rows().get(*n as usize).map(|r| r.id.clone())
                    }
                    _ => None,
                };
                if let Some(id) = picked {
                    self.selected_item = Some(id.clone());
                    return MenuEventOutcome::Patches(vec![
                        MenuPatch::SetText {
                            widget_id: "preview_status".to_string(),
                            text: format!("Previewing: {id}"),
                        },
                        MenuPatch::SetRows {
                            widget_id: "preview_list".to_string(),
                            rows: self.filtered_rows(),
                        },
                    ]);
                }
                MenuEventOutcome::None
            }
            "btn_clear" => {
                self.selected_item = None;
                MenuEventOutcome::Patches(vec![
                    MenuPatch::SetText {
                        widget_id: "preview_status".to_string(),
                        text: "Select an item to preview.".to_string(),
                    },
                    MenuPatch::SetRows {
                        widget_id: "preview_list".to_string(),
                        rows: self.filtered_rows(),
                    },
                ])
            }
            "btn_close" => MenuEventOutcome::Close,
            _ => MenuEventOutcome::None,
        }
    }
}

fn parse_moved_payload(payload: &Value) -> Option<[f32; 2]> {
    match payload {
        Value::Object(map) => {
            let x = match map.get("x") {
                Some(Value::Number(n)) if n.is_finite() => *n as f32,
                _ => return None,
            };
            let y = match map.get("y") {
                Some(Value::Number(n)) if n.is_finite() => *n as f32,
                _ => return None,
            };
            Some([x, y])
        }
        Value::List(list) if list.len() >= 2 => {
            let x = match list.first() {
                Some(Value::Number(n)) if n.is_finite() => *n as f32,
                _ => return None,
            };
            let y = match list.get(1) {
                Some(Value::Number(n)) if n.is_finite() => *n as f32,
                _ => return None,
            };
            Some([x, y])
        }
        _ => None,
    }
}

fn parse_selected_index(payload: &Value, items: &[String]) -> Option<usize> {
    match payload {
        Value::Number(n) if n.is_finite() && *n >= 0.0 => {
            let idx = *n as usize;
            (idx < items.len()).then_some(idx)
        }
        Value::String(s) => items.iter().position(|item| item == s),
        _ => None,
    }
}

/// Bevy resource holding production custom menu states and one-time initialization flags.
#[derive(Resource, Default)]
pub(crate) struct CustomMenusState {
    pub initialized: bool,
    pub mod_manager: ModManagerState,
    pub wardrobe_preview: WardrobePreviewState,
}

pub(crate) fn is_builtin_custom_menu(id: &str) -> bool {
    id == MOD_MANAGER_ID || id == WARDROBE_PREVIEW_ID
}

fn ensure_registered(o: &mut Overlay, state: Option<&CustomMenusState>) {
    if o.windows.custom_spec(MOD_MANAGER_ID).is_none() {
        let spec = state
            .map(|s| s.mod_manager.spec())
            .unwrap_or_else(|| ModManagerState::default().spec());
        o.windows.register_custom_menu(spec, true);
    }
    if o.windows.custom_spec(WARDROBE_PREVIEW_ID).is_none() {
        let spec = state
            .map(|s| s.wardrobe_preview.spec())
            .unwrap_or_else(|| WardrobePreviewState::default().spec());
        o.windows.register_custom_menu(spec, true);
    }
}

/// Toggles a built-in custom menu from the menubar or Escape menu.
pub(crate) fn toggle_builtin_menu(o: &mut Overlay, id: &str) {
    ensure_registered(o, None);
    if o.game_options_open {
        super::close_game_options(o);
        o.windows.remove_escape("__shipped:game_options");
    }
    o.windows.toggle(id, &o.thread);
}

/// Syncs dynamic Escape-menu buttons once and drains custom menu events every frame.
pub(super) fn sync_and_drain(
    mut overlay: ResMut<Overlay>,
    mut state: ResMut<CustomMenusState>,
) {
    let o = &mut *overlay;
    if !state.initialized {
        state.initialized = true;
        ensure_registered(o, Some(&state));
        o.thread.set_escape_menu_buttons(vec![
            ("save".to_string(), "SAVE GAME".to_string()),
            ("load".to_string(), "LOAD GAME".to_string()),
            (MOD_MANAGER_ID.to_string(), "MOD MANAGER".to_string()),
        ]);
    }

    for ev in o.thread.drain_custom_menu_events() {
        if ev.menu_id == "game_options"
            && ev.widget_id == MOD_MANAGER_ID
            && ev.kind == CustomMenuEventKind::Click
        {
            toggle_builtin_menu(o, MOD_MANAGER_ID);
            continue;
        }
        let outcome = match ev.menu_id.as_str() {
            MOD_MANAGER_ID => {
                let res = state.mod_manager.handle_event(&ev);
                if let Some(spec) = o.windows.custom_spec_mut(MOD_MANAGER_ID) {
                    *spec = state.mod_manager.spec();
                }
                res
            }
            WARDROBE_PREVIEW_ID => {
                let res = state.wardrobe_preview.handle_event(&ev);
                if let Some(spec) = o.windows.custom_spec_mut(WARDROBE_PREVIEW_ID) {
                    *spec = state.wardrobe_preview.spec();
                }
                res
            }
            _ => MenuEventOutcome::None,
        };

        match outcome {
            MenuEventOutcome::None => {}
            MenuEventOutcome::Patches(patches) => {
                if o.windows.is_open(&ev.menu_id) {
                    o.windows.set_focused(&ev.menu_id, true);
                    o.thread.patch_custom_menu(&ev.menu_id, patches);
                }
            }
            MenuEventOutcome::Close => {
                o.thread.set_custom_menu_visible(&ev.menu_id, false);
                o.windows.set_custom_state(&ev.menu_id, CustomMenuState::Hidden);
            }
            MenuEventOutcome::Moved(_) => {
                if o.windows.is_open(&ev.menu_id) {
                    o.windows.set_focused(&ev.menu_id, true);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flash::{WindowRegistry, WindowSpec};

    #[test]
    fn ordered_escape_stack_closes_topmost_only() {
        let mut reg = WindowRegistry::default();
        reg.register_custom_menu(ModManagerState::default().spec(), true);
        reg.register_custom_menu(WardrobePreviewState::default().spec(), true);

        // Open inventory (shipped), then Mod Manager, then Wardrobe Preview.
        reg.reconcile_shipped_escape("__shipped:inventory", true);
        reg.set_custom_state(MOD_MANAGER_ID, CustomMenuState::Mounted);
        reg.set_custom_state(WARDROBE_PREVIEW_ID, CustomMenuState::Mounted);

        assert_eq!(
            reg.escape_stack(),
            &[
                "__shipped:inventory",
                MOD_MANAGER_ID,
                WARDROBE_PREVIEW_ID
            ]
        );
        assert!(reg.any_custom_open_or_focused());

        // Focusing Mod Manager brings it to the top of the Escape stack.
        reg.set_focused(MOD_MANAGER_ID, true);
        assert_eq!(
            reg.escape_stack(),
            &[
                "__shipped:inventory",
                WARDROBE_PREVIEW_ID,
                MOD_MANAGER_ID
            ]
        );

        // First Escape closes only Mod Manager.
        assert_eq!(reg.pop_topmost_escape().as_deref(), Some(MOD_MANAGER_ID));
        assert_eq!(
            reg.custom_state(MOD_MANAGER_ID),
            Some(CustomMenuState::Hidden)
        );
        assert!(!reg.is_open(MOD_MANAGER_ID));
        assert!(reg.is_open(WARDROBE_PREVIEW_ID));

        // Second Escape closes only Wardrobe Preview.
        assert_eq!(
            reg.pop_topmost_escape().as_deref(),
            Some(WARDROBE_PREVIEW_ID)
        );
        assert!(!reg.any_custom_open_or_focused());

        // Third Escape closes shipped inventory.
        assert_eq!(
            reg.pop_topmost_escape().as_deref(),
            Some("__shipped:inventory")
        );

        // Fourth Escape sees an empty stack.
        assert_eq!(reg.pop_topmost_escape(), None);
    }

    #[test]
    fn non_escape_window_is_skipped_on_escape_stack() {
        let mut reg = WindowRegistry::default();
        reg.register(WindowSpec {
            id: "pinned_hud".to_string(),
            open: true,
            focused: false,
            toggle_event: None,
            close_aliases: Vec::new(),
            frees_cursor: false,
            closes_on_escape: false,
            is_custom: false,
            custom_state: None,
            custom_spec: None,
        });
        assert_eq!(reg.pop_topmost_escape(), None);
        assert!(reg.is_open("pinned_hud"));
    }

    #[test]
    fn mod_manager_search_checkbox_profile_and_move_events() {
        let mut state = ModManagerState::default();
        let all_count = state.filtered_rows().len();
        assert_eq!(all_count, 4);

        // Search filtering emits SetRows with matching entries.
        let outcome = state.handle_event(&CustomMenuEvent {
            menu_id: MOD_MANAGER_ID.to_string(),
            widget_id: "mod_search".to_string(),
            kind: CustomMenuEventKind::Change,
            payload: Value::String("wardrobe".to_string()),
        });
        let MenuEventOutcome::Patches(patches) = outcome else {
            panic!("expected patches");
        };
        assert!(matches!(
            &patches[0],
            MenuPatch::SetRows { widget_id, rows } if widget_id == "mod_list" && rows.len() == 1
        ));

        // Clear search and enable sim-only checkbox.
        state.handle_event(&CustomMenuEvent {
            menu_id: MOD_MANAGER_ID.to_string(),
            widget_id: "mod_search".to_string(),
            kind: CustomMenuEventKind::Change,
            payload: Value::String(String::new()),
        });
        let outcome = state.handle_event(&CustomMenuEvent {
            menu_id: MOD_MANAGER_ID.to_string(),
            widget_id: "only_sim_mods".to_string(),
            kind: CustomMenuEventKind::Change,
            payload: Value::Bool(true),
        });
        let MenuEventOutcome::Patches(patches) = outcome else {
            panic!("expected patches");
        };
        let MenuPatch::SetRows { rows, .. } = &patches[0] else {
            panic!("expected SetRows");
        };
        assert_eq!(rows.len(), 2);

        // Profile selection filters further.
        state.handle_event(&CustomMenuEvent {
            menu_id: MOD_MANAGER_ID.to_string(),
            widget_id: "only_sim_mods".to_string(),
            kind: CustomMenuEventKind::Change,
            payload: Value::Bool(false),
        });
        let outcome = state.handle_event(&CustomMenuEvent {
            menu_id: MOD_MANAGER_ID.to_string(),
            widget_id: "profile_select".to_string(),
            kind: CustomMenuEventKind::Change,
            payload: Value::String("Cosmetic".to_string()),
        });
        let MenuEventOutcome::Patches(patches) = outcome else {
            panic!("expected patches");
        };
        let MenuPatch::SetRows { rows, .. } = &patches[0] else {
            panic!("expected SetRows");
        };
        assert_eq!(rows.len(), 2);

        // Moved(x, y) persists position into spec().
        let mut obj = std::collections::BTreeMap::new();
        obj.insert("x".to_string(), Value::Number(120.0));
        obj.insert("y".to_string(), Value::Number(85.0));
        let outcome = state.handle_event(&CustomMenuEvent {
            menu_id: MOD_MANAGER_ID.to_string(),
            widget_id: "chrome".to_string(),
            kind: CustomMenuEventKind::Moved,
            payload: Value::Object(obj),
        });
        assert_eq!(outcome, MenuEventOutcome::Moved([120.0, 85.0]));
        assert_eq!(state.spec().anchor, MenuAnchor::top_left(120.0, 85.0));

        // Close button emits Close.
        let outcome = state.handle_event(&CustomMenuEvent {
            menu_id: MOD_MANAGER_ID.to_string(),
            widget_id: "btn_close".to_string(),
            kind: CustomMenuEventKind::Click,
            payload: Value::Null,
        });
        assert_eq!(outcome, MenuEventOutcome::Close);
    }

    #[test]
    fn mod_manager_toggles_mod_off_on_off_on_and_keeps_rows_clickable() {
        let mut state = ModManagerState::default();
        let initial_rows = state.filtered_rows();
        assert_eq!(initial_rows.len(), 4);
        assert!(
            initial_rows.iter().all(|r| r.enabled),
            "every Mod Manager row must have ListRow.enabled = true so [OFF] rows remain clickable"
        );
        // Index 2 (`mod_talent_presets`) starts disabled (`[OFF]`).
        assert_eq!(initial_rows[2].id, "mod_talent_presets");
        assert!(initial_rows[2].label.starts_with("[OFF] "));
        assert!(!initial_rows[2].checked);

        // Toggle OFF -> ON -> OFF -> ON on every click.
        let expected_states = [
            (true, "[ON] Discipline Loadout Presets"),
            (false, "[OFF] Discipline Loadout Presets"),
            (true, "[ON] Discipline Loadout Presets"),
            (false, "[OFF] Discipline Loadout Presets"),
        ];
        for (expected_on, expected_label) in expected_states {
            let outcome = state.handle_event(&CustomMenuEvent {
                menu_id: MOD_MANAGER_ID.to_string(),
                widget_id: "mod_list".to_string(),
                kind: CustomMenuEventKind::RowSelect,
                payload: Value::Number(2.0),
            });
            let MenuEventOutcome::Patches(patches) = outcome else {
                panic!("expected SetRows patch on mod toggle");
            };
            let MenuPatch::SetRows { widget_id, rows } = &patches[0] else {
                panic!("expected MenuPatch::SetRows");
            };
            assert_eq!(widget_id, "mod_list");
            assert!(
                rows.iter().all(|r| r.enabled),
                "all rows must stay clickable (enabled = true) after toggling"
            );
            assert_eq!(rows[2].label, expected_label);
            assert_eq!(rows[2].checked, expected_on);
        }
    }

    #[test]
    fn wardrobe_preview_tabs_and_selection_emit_patches() {
        let mut state = WardrobePreviewState::default();
        let outcome = state.handle_event(&CustomMenuEvent {
            menu_id: WARDROBE_PREVIEW_ID.to_string(),
            widget_id: "preview_tabs".to_string(),
            kind: CustomMenuEventKind::TabSelect,
            payload: Value::Number(1.0),
        });
        let MenuEventOutcome::Patches(patches) = outcome else {
            panic!("expected patches");
        };
        let MenuPatch::SetRows { rows, .. } = &patches[0] else {
            panic!("expected SetRows");
        };
        assert_eq!(rows[0].id, "wpn_lightsaber");

        let outcome = state.handle_event(&CustomMenuEvent {
            menu_id: WARDROBE_PREVIEW_ID.to_string(),
            widget_id: "preview_list".to_string(),
            kind: CustomMenuEventKind::RowSelect,
            payload: Value::String("wpn_lightsaber".to_string()),
        });
        let MenuEventOutcome::Patches(patches) = outcome else {
            panic!("expected patches");
        };
        assert!(matches!(
            &patches[0],
            MenuPatch::SetText { widget_id, text } if widget_id == "preview_status" && text.contains("wpn_lightsaber")
        ));
    }

    #[test]
    fn mod_options_provider_handles_option_changes() {
        let provider = ModOptionsProvider::default();
        assert_eq!(provider.pages().len(), 1);
        assert_eq!(provider.pages()[0].tab, "OpenHero");
        assert_eq!(provider.pages()[0].page, "Mods");
        assert!(provider.on_option_change(false, "openhero_mods_auto_apply", &Value::Bool(false)));
        assert!(!provider.auto_apply.load(Ordering::Relaxed));
    }

    #[test]
    fn set_focused_on_closed_custom_menu_is_ignored() {
        let mut reg = WindowRegistry::default();
        reg.register_custom_menu(ModManagerState::default().spec(), true);
        reg.set_custom_state(MOD_MANAGER_ID, CustomMenuState::Mounted);
        reg.set_custom_state(MOD_MANAGER_ID, CustomMenuState::Hidden);
        assert!(!reg.any_custom_open_or_focused());

        reg.set_focused(MOD_MANAGER_ID, true);
        assert!(
            !reg.any_custom_open_or_focused(),
            "focusing a closed custom menu must not trap any_custom_open_or_focused"
        );
        assert!(reg.escape_stack().is_empty());
    }
}
