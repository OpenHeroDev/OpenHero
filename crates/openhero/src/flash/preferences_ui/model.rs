//! Preferences window state model: tabs, categories, snapshot/apply/cancel/reset
//! semantics, keybinding capture and conflict detection, and `OptionPageProvider`
//! routing.

use std::collections::BTreeMap;

use crate::menu_focus::symbols::{self, Family};
use bevy::prelude::*;
use flash_hud::Value;
use flash_hud::options::{CustomOptionPage, OptionControlKind, OptionPageRegistry};
use input::options::{self as opts, CombatStyle, Gameplay, KEYBOARD, PAD, SubtitleStyle};
use input::{Action, Binding, Modifiers, PadButton, Profile, Source};
use openhero_state::menu_pad::ButtonChanges;
use viewer::display::{Display, DisplayMode};
use viewer_combat::combat_input::quick_key_place;

use super::super::{Overlay, inventory_ui};

/// Resolutions offered in the Graphics page, matching `panels_sync::RESOLUTIONS`.
pub(crate) const RESOLUTIONS: [&str; 11] = [
    "1280x720",
    "1280x800",
    "1366x768",
    "1440x900",
    "1600x900",
    "1680x1050",
    "1920x1080",
    "1920x1200",
    "2560x1440",
    "2560x1600",
    "3840x2160",
];

/// Bottom tab strip entries in the Preferences window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(crate) enum PrefsTab {
    #[default]
    Game,
    KeyBindings,
    Addons,
}

impl PrefsTab {
    pub(crate) const ALL: [Self; 3] = [Self::Game, Self::KeyBindings, Self::Addons];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Game => "GAME",
            Self::KeyBindings => "KEY BINDINGS",
            Self::Addons => "ADDONS",
        }
    }
}

/// Built-in sidebar categories under the `GAME` tab: the settings SWTOR has
/// as well, OpenHero's rendering settings, such as upscaling, and the testing
/// tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(crate) enum GameCategory {
    #[default]
    Graphics,
    ControlsCamera,
    UserInterface,
    Nameplates,
    Sound,
    SocialChat,
    Testing,
}

impl GameCategory {
    pub(crate) const BUILTIN: [Self; 7] = [
        Self::Graphics,
        Self::ControlsCamera,
        Self::UserInterface,
        Self::Nameplates,
        Self::Sound,
        Self::SocialChat,
        Self::Testing,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Graphics => "GRAPHICS",
            Self::ControlsCamera => "CONTROLS & CAMERA",
            Self::UserInterface => "USER INTERFACE",
            Self::Nameplates => "NAMEPLATES",
            Self::Sound => "SOUND",
            Self::SocialChat => "SOCIAL & CHAT",
            Self::Testing => "TESTING",
        }
    }
}

/// Sidebar categories under the `ADDONS` tab for OpenHero's own features,
/// which SWTOR does not have. The effects it adds to the look of the world and
/// the characters are here too. Its rendering settings, such as upscaling and
/// simplified shaders, are on the Graphics page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum FeatureCategory {
    Combat,
    Camera,
    TacticalStyle,
    ActionStyle,
    LightsaberEffects,
    VisualEffects,
    Interface,
    Menubar,
    Gamepad,
}

impl FeatureCategory {
    pub(crate) const ALL: [Self; 9] = [
        Self::Combat,
        Self::Camera,
        Self::TacticalStyle,
        Self::ActionStyle,
        Self::LightsaberEffects,
        Self::VisualEffects,
        Self::Interface,
        Self::Menubar,
        Self::Gamepad,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Combat => "COMBAT",
            Self::Camera => "CAMERA",
            Self::TacticalStyle => "TACTICAL STYLE",
            Self::ActionStyle => "ACTION STYLE",
            Self::LightsaberEffects => "LIGHTSABERS & BLASTERS",
            Self::VisualEffects => "VISUAL EFFECTS",
            Self::Interface => "INTERFACE",
            Self::Menubar => "MENUBAR",
            Self::Gamepad => "GAMEPAD",
        }
    }
}

/// Sidebar categories under the `KEY BINDINGS` tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(crate) enum KeyBindCategory {
    #[default]
    CombatQuickbar,
    MovementCamera,
    TargetingInterface,
    /// The windows of the interface, all that the menu bar opens.
    Menus,
}

impl KeyBindCategory {
    pub(crate) const ALL: [Self; 4] = [
        Self::CombatQuickbar,
        Self::MovementCamera,
        Self::TargetingInterface,
        Self::Menus,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::CombatQuickbar => "COMBAT & QUICKBAR",
            Self::MovementCamera => "MOVEMENT & CAMERA",
            Self::TargetingInterface => "TARGETING & INTERFACE",
            Self::Menus => "MENUS & WINDOWS",
        }
    }
}

/// Active input profile edited in the `KEY BINDINGS` tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(crate) enum KeyBindProfileKind {
    #[default]
    KeyboardMouse,
    Gamepad,
}

impl KeyBindProfileKind {
    pub(crate) const ALL: [Self; 2] = [Self::KeyboardMouse, Self::Gamepad];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::KeyboardMouse => "Keyboard & Mouse",
            Self::Gamepad => "Gamepad",
        }
    }
}

/// Active sidebar selection for any tab, including dynamic `OptionPageProvider`
/// pages (leaving room for Issue #72 Addon Settings under `Addons`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum SidebarItem {
    Game(GameCategory),
    KeyBind(KeyBindCategory),
    AddonsInstalled,
    Feature(FeatureCategory),
    CustomPage { tab: String, page: String },
}

impl SidebarItem {
    pub(crate) fn label(&self) -> String {
        match self {
            Self::Game(cat) => cat.label().to_string(),
            Self::KeyBind(cat) => cat.label().to_string(),
            Self::AddonsInstalled => "INSTALLED ADDONS".to_string(),
            Self::Feature(cat) => cat.label().to_string(),
            Self::CustomPage { page, .. } => page.to_ascii_uppercase(),
        }
    }

    /// The heading the sidebar puts over a run of these items, on a tab that
    /// has more than one kind.
    pub(crate) fn heading(&self) -> Option<&'static str> {
        match self {
            Self::AddonsInstalled => Some("ADDONS"),
            Self::Feature(_) => Some("OPENHERO FEATURES"),
            Self::CustomPage { tab, .. } if tab.eq_ignore_ascii_case("Addons") => {
                Some("ADDON SETTINGS")
            }
            _ => None,
        }
    }

    /// Returns true if this page commits actions immediately instead of
    /// deferring to `Apply` / `OK` / `Cancel`.
    pub(crate) fn is_immediate(&self) -> bool {
        matches!(
            self,
            Self::AddonsInstalled | Self::Feature(FeatureCategory::Menubar)
        )
    }
}

/// Returns the ordered sidebar items for `tab`, appending any registered
/// `OptionPageProvider` pages matching that tab. The list of installed addons
/// comes last on its tab.
pub(crate) fn sidebar_items(tab: PrefsTab, custom_pages: &[CustomOptionPage]) -> Vec<SidebarItem> {
    let mut items = Vec::new();
    match tab {
        PrefsTab::Game => {
            for cat in GameCategory::BUILTIN {
                items.push(SidebarItem::Game(cat));
            }
            for cp in custom_pages {
                if !cp.tab.eq_ignore_ascii_case("Addons")
                    && !cp.tab.eq_ignore_ascii_case("Key Bindings")
                {
                    items.push(SidebarItem::CustomPage {
                        tab: cp.tab.clone(),
                        page: cp.page.clone(),
                    });
                }
            }
        }
        PrefsTab::KeyBindings => {
            for cat in KeyBindCategory::ALL {
                items.push(SidebarItem::KeyBind(cat));
            }
        }
        PrefsTab::Addons => {
            items.extend(FeatureCategory::ALL.map(SidebarItem::Feature));
            for cp in custom_pages {
                if cp.tab.eq_ignore_ascii_case("Addons") {
                    items.push(SidebarItem::CustomPage {
                        tab: cp.tab.clone(),
                        page: cp.page.clone(),
                    });
                }
            }
            items.push(SidebarItem::AddonsInstalled);
        }
    }
    items
}

/// Reads all registered `OptionPageProvider` pages from `OptionPageRegistry::global()`.
pub(crate) fn load_custom_pages() -> Vec<CustomOptionPage> {
    let Ok(reg) = OptionPageRegistry::global().read() else {
        return Vec::new();
    };
    reg.providers().iter().flat_map(|p| p.pages()).collect()
}

/// Dispatches a custom `OptionPageProvider` option change through
/// `OptionPageRegistry::global()`.
pub(crate) fn dispatch_custom_option_change(
    pre_change: bool,
    id: &str,
    kind: &OptionControlKind,
) -> bool {
    let value = match kind {
        OptionControlKind::Bool { current_val, .. } => Value::Bool(*current_val),
        OptionControlKind::Float { current_val, .. } => Value::Number(*current_val),
        OptionControlKind::Enum { current_val, .. } => Value::String(current_val.clone()),
    };
    let cmd = if pre_change {
        "cmdOptionPreChangeCallback"
    } else {
        "cmdSetOptionValue"
    };
    OptionPageRegistry::global()
        .read()
        .is_ok_and(|reg| reg.route_command(cmd, &[Value::String(id.to_string()), value]))
}

/// Window mode display name matching `panels_sync::window_mode_name`.
pub(crate) fn window_mode_name(mode: DisplayMode) -> &'static str {
    match mode {
        DisplayMode::Window => "Windowed",
        DisplayMode::Borderless => "Fullscreen (Windowed)",
        DisplayMode::Fullscreen => "Fullscreen",
    }
}

pub(crate) fn window_mode_from_name(name: &str) -> Option<DisplayMode> {
    match name {
        "Windowed" => Some(DisplayMode::Window),
        "Fullscreen (Windowed)" => Some(DisplayMode::Borderless),
        "Fullscreen" => Some(DisplayMode::Fullscreen),
        _ => None,
    }
}

pub(crate) fn build_resolution_choices(current: Option<UVec2>) -> Vec<String> {
    let mut resolutions: Vec<String> = RESOLUTIONS.iter().map(|r| (*r).to_string()).collect();
    if let Some(size) = current {
        let label = format!("{}x{}", size.x, size.y);
        if !resolutions.contains(&label) {
            resolutions.push(label);
            resolutions.sort_by_key(|r| {
                viewer::display::size_named(r)
                    .map_or(0, |s| u64::from(s.x) * 100_000 + u64::from(s.y))
            });
        }
    }
    resolutions
}

/// Complete snapshot of all editable Preferences state.
#[derive(Debug, Clone)]
pub(crate) struct PreferencesSnapshot {
    pub gameplay: Gameplay,
    pub display: Display,
    pub available_resolutions: Vec<String>,
    pub dlss_available: bool,
    pub style: CombatStyle,
    pub hud_profiles: Vec<String>,
    /// The layout of every combat style without one of its own.
    pub hud_profile: usize,
    /// The layouts of single combat styles, by [`CombatStyle::key`].
    pub hud_style_profiles: BTreeMap<String, String>,
    pub hud_scale: f32,
    /// The windows with a size of their own are to have the size of all others.
    pub one_window_size: bool,
    pub subtitle: SubtitleStyle,
    pub player_models: Vec<String>,
    pub player_model: usize,
    pub kb_profile: Profile,
    pub pad_profile: Profile,
    pub custom_pages: Vec<CustomOptionPage>,
    pub custom_values: BTreeMap<String, OptionControlKind>,
}

fn profiles_equal(a: &Profile, b: &Profile) -> bool {
    a.binds == b.binds
        && (a.dead_zone - b.dead_zone).abs() < 1e-6
        && (a.look_speed - b.look_speed).abs() < 1e-6
        && (a.mouse_speed - b.mouse_speed).abs() < 1e-6
        && a.invert_y == b.invert_y
        && a.chord_triggers == b.chord_triggers
}

/// Puts the changes made between `original` and `draft` on `onto`, and leaves
/// everything else there as it was.
fn carry_profile_changes(original: &Profile, draft: &Profile, onto: &mut Profile) {
    for (binding, action) in &original.binds {
        if draft.binds.get(binding) != Some(action) && onto.binds.get(binding) == Some(action) {
            onto.binds.remove(binding);
        }
    }
    for (binding, action) in &draft.binds {
        if original.binds.get(binding) != Some(action) {
            onto.binds.insert(binding.clone(), *action);
        }
    }
    if (draft.dead_zone - original.dead_zone).abs() >= 1e-6 {
        onto.dead_zone = draft.dead_zone;
    }
    if (draft.look_speed - original.look_speed).abs() >= 1e-6 {
        onto.look_speed = draft.look_speed;
    }
    if (draft.mouse_speed - original.mouse_speed).abs() >= 1e-6 {
        onto.mouse_speed = draft.mouse_speed;
    }
    if draft.invert_y != original.invert_y {
        onto.invert_y = draft.invert_y;
    }
    if draft.chord_triggers != original.chord_triggers {
        onto.chord_triggers = draft.chord_triggers;
    }
}

impl PartialEq for PreferencesSnapshot {
    fn eq(&self, other: &Self) -> bool {
        self.gameplay == other.gameplay
            && self.display == other.display
            && self.style == other.style
            && self.hud_profile == other.hud_profile
            && self.hud_style_profiles == other.hud_style_profiles
            && (self.hud_scale - other.hud_scale).abs() < 1e-4
            && self.one_window_size == other.one_window_size
            && self.subtitle == other.subtitle
            && self.player_model == other.player_model
            && profiles_equal(&self.kb_profile, &other.kb_profile)
            && profiles_equal(&self.pad_profile, &other.pad_profile)
            && self.custom_values == other.custom_values
    }
}

/// Manages `original` vs `draft` snapshot/apply/cancel/reset-page semantics.
#[derive(Debug, Clone)]
pub(crate) struct PreferencesDraft {
    pub original: PreferencesSnapshot,
    pub draft: PreferencesSnapshot,
    pub dirty: bool,
    /// The window was opened on character select, where nobody is played yet.
    /// What belongs to a played character stays as it is there.
    pub at_select: bool,
}

impl PreferencesDraft {
    /// Captures live engine state into a fresh [`PreferencesDraft`].
    pub(crate) fn capture(
        game: &crate::Game,
        display: &Display,
        window_size: Option<UVec2>,
    ) -> Self {
        let custom_pages = load_custom_pages();
        let mut custom_values = BTreeMap::new();
        for page in &custom_pages {
            for opt in &page.options {
                custom_values.insert(opt.id.clone(), opt.kind.clone());
            }
        }
        let kb_profile = game
            .mapper
            .profiles
            .get(KEYBOARD)
            .cloned()
            .unwrap_or_else(|| opts::defaults(game.style).0);
        let pad_profile = game
            .mapper
            .profiles
            .get(PAD)
            .cloned()
            .unwrap_or_else(|| opts::defaults(game.style).1);

        let available_resolutions = build_resolution_choices(display.size.or(window_size));

        let snapshot = PreferencesSnapshot {
            gameplay: game.menu.gameplay,
            display: display.clone(),
            available_resolutions,
            dlss_available: viewer::fsr::dlss_available(),
            style: game.style,
            hud_profiles: game.menu.hud_profiles.clone(),
            hud_profile: game.menu.hud_shared_profile,
            hud_style_profiles: game.menu.hud_style_profiles.clone(),
            hud_scale: game.menu.hud_scale_value(),
            one_window_size: false,
            subtitle: game.menu.subtitle,
            player_models: game.menu.players.clone(),
            player_model: game.menu.player,
            kb_profile,
            pad_profile,
            custom_pages,
            custom_values,
        };
        Self {
            original: snapshot.clone(),
            draft: snapshot,
            dirty: false,
            at_select: crate::charselect::active(),
        }
    }

    pub(crate) fn recompute_dirty(&mut self) {
        self.dirty = self.draft != self.original;
    }

    /// Discards all uncommitted edits and restores `original`.
    pub(crate) fn cancel(&mut self) {
        self.draft = self.original.clone();
        self.dirty = false;
    }

    /// Resets only the currently active page's fields in `draft` to defaults.
    pub(crate) fn reset_page(&mut self, item: &SidebarItem, kb_kind: KeyBindProfileKind) {
        match item {
            SidebarItem::Game(GameCategory::Graphics) => {
                let def_gp = Gameplay::default();
                self.draft.display = Display::default();
                // The lightsaber effects, with the blaster marks, and the
                // visual effects have pages of their own.
                let now = self.draft.gameplay.graphics;
                self.draft.gameplay.graphics = opts::Graphics {
                    saber_marks: now.saber_marks,
                    blaster_marks: now.blaster_marks,
                    saber_smear: now.saber_smear,
                    round_sabers: now.round_sabers,
                    dismemberment: now.dismemberment,
                    decapitation: now.decapitation,
                    animated_deaths: now.animated_deaths,
                    dismemberment_rate: now.dismemberment_rate,
                    bending_grass: now.bending_grass,
                    cuttable_grass: now.cuttable_grass,
                    shoreline_foam: now.shoreline_foam,
                    more_effect_lights: now.more_effect_lights,
                    bolt_lights: now.bolt_lights,
                    hide_open_phase_walls: now.hide_open_phase_walls,
                    npc_cloth_simulation: now.npc_cloth_simulation,
                    conversation_cloth_simulation: now.conversation_cloth_simulation,
                    ..def_gp.graphics
                };
                self.draft.gameplay.prop_detail = def_gp.prop_detail;
                self.draft.gameplay.shadow_quality = def_gp.shadow_quality;
                self.draft.gameplay.shadow_distance = def_gp.shadow_distance;
                self.draft.gameplay.cloth_physics = def_gp.cloth_physics;
                self.draft.gameplay.fx_quality = def_gp.fx_quality;
                self.draft.gameplay.fx_limit = def_gp.fx_limit;
            }
            SidebarItem::Game(GameCategory::ControlsCamera) => {
                let def_gp = Gameplay::default();
                self.draft.gameplay.smart_camera = def_gp.smart_camera;
                self.draft.gameplay.ability_queue_ms = def_gp.ability_queue_ms;
                self.draft.gameplay.auto_target_closest = def_gp.auto_target_closest;
                let (def_kb, def_pad) = opts::defaults(self.draft.style);
                self.draft.kb_profile.mouse_speed = def_kb.mouse_speed;
                self.draft.kb_profile.invert_y = def_kb.invert_y;
                self.draft.pad_profile.invert_y = def_pad.invert_y;
            }
            SidebarItem::Game(GameCategory::UserInterface) => {
                let def_gp = Gameplay::default();
                self.draft.gameplay.reply_highlight = def_gp.reply_highlight;
                self.draft.gameplay.reply_signs = def_gp.reply_signs;
                self.draft.hud_profile = 0;
                self.draft.hud_scale = 1.0;
                self.draft.gameplay.menu_scale = def_gp.menu_scale;
                self.draft.gameplay.window_size_bars = def_gp.window_size_bars;
                self.draft.one_window_size = true;
                self.draft.gameplay.flytext = def_gp.flytext;
                self.draft.gameplay.flytext_scale = def_gp.flytext_scale;
            }
            SidebarItem::Game(GameCategory::Nameplates) => {
                let def_gp = Gameplay::default();
                self.draft.gameplay.nameplate_show_self = def_gp.nameplate_show_self;
                self.draft.gameplay.nameplate_show_friendly_npcs =
                    def_gp.nameplate_show_friendly_npcs;
                self.draft.gameplay.nameplate_show_enemy_npcs = def_gp.nameplate_show_enemy_npcs;
                self.draft.gameplay.nameplate_show_companion = def_gp.nameplate_show_companion;
                self.draft.gameplay.nameplate_scale_with_distance =
                    def_gp.nameplate_scale_with_distance;
                self.draft.gameplay.nameplate_health_only_damaged =
                    def_gp.nameplate_health_only_damaged;
                self.draft.gameplay.nameplate_always_show = def_gp.nameplate_always_show;
                self.draft.gameplay.nameplate_friendly_health_bar =
                    def_gp.nameplate_friendly_health_bar;
                self.draft.gameplay.nameplate_enemy_health_bar = def_gp.nameplate_enemy_health_bar;
            }
            SidebarItem::Game(GameCategory::Testing) => {
                let def_gp = Gameplay::default();
                if !self.at_select {
                    self.draft.gameplay.loadout = def_gp.loadout;
                    self.draft.gameplay.discipline = def_gp.discipline;
                    self.draft.player_model = 0;
                    self.draft.gameplay.god_mode = def_gp.god_mode;
                    self.draft.gameplay.autoplay = def_gp.autoplay;
                }
                self.draft.gameplay.unlock_all_appearances = def_gp.unlock_all_appearances;
                self.draft.gameplay.sim_pop = def_gp.sim_pop;
            }
            SidebarItem::Feature(cat) => self.reset_feature(*cat),
            SidebarItem::KeyBind(cat) => {
                let (def_kb, def_pad) = opts::defaults(self.draft.style);
                let (target, def_prof) = match kb_kind {
                    KeyBindProfileKind::KeyboardMouse => (&mut self.draft.kb_profile, &def_kb),
                    KeyBindProfileKind::Gamepad => (&mut self.draft.pad_profile, &def_pad),
                };
                for row in keybind_rows(*cat) {
                    let action = row.action_for(kb_kind, self.draft.style);
                    reset_action_to_default(target, def_prof, action);
                }
            }
            SidebarItem::CustomPage { tab, page } => {
                if let Some(cp) = self
                    .draft
                    .custom_pages
                    .iter()
                    .find(|p| p.tab == *tab && p.page == *page)
                {
                    for opt in &cp.options {
                        let reset_kind = match &opt.kind {
                            OptionControlKind::Bool { default_val, .. } => {
                                OptionControlKind::Bool {
                                    default_val: *default_val,
                                    current_val: *default_val,
                                }
                            }
                            OptionControlKind::Float {
                                default_val,
                                min_val,
                                max_val,
                                step,
                                ..
                            } => OptionControlKind::Float {
                                default_val: *default_val,
                                current_val: *default_val,
                                min_val: *min_val,
                                max_val: *max_val,
                                step: *step,
                            },
                            OptionControlKind::Enum {
                                default_val, items, ..
                            } => OptionControlKind::Enum {
                                default_val: default_val.clone(),
                                current_val: default_val.clone(),
                                items: items.clone(),
                            },
                        };
                        self.draft.custom_values.insert(opt.id.clone(), reset_kind);
                    }
                }
            }
            SidebarItem::Game(GameCategory::Sound | GameCategory::SocialChat)
            | SidebarItem::AddonsInstalled => {}
        }
        self.recompute_dirty();
    }

    /// Resets one page of OpenHero's own features.
    fn reset_feature(&mut self, cat: FeatureCategory) {
        let def = Gameplay::default();
        let def_sub = SubtitleStyle::default();
        let gp = &mut self.draft.gameplay;
        let sub = &mut self.draft.subtitle;
        match cat {
            FeatureCategory::Combat => {
                self.draft.style = CombatStyle::default();
                gp.auto_face_target = def.auto_face_target;
                gp.random_flurry = def.random_flurry;
                if !self.at_select {
                    gp.set_rules(def.rules());
                }
                gp.ability_wheel = def.ability_wheel;
                gp.ability_wheel_slow = def.ability_wheel_slow;
            }
            FeatureCategory::Camera => {
                gp.camera_side_offset = def.camera_side_offset;
                gp.camera_vertical_offset = def.camera_vertical_offset;
                gp.action_shoulder_offset = def.action_shoulder_offset;
                gp.action_vertical_offset = def.action_vertical_offset;
                gp.action_shoulder_left = def.action_shoulder_left;
                gp.action_dynamic_fov = def.action_dynamic_fov;
                gp.action_free_orbit_ooc = def.action_free_orbit_ooc;
                gp.first_person = def.first_person;
                gp.first_person_fov = def.first_person_fov;
                gp.first_person_bob = def.first_person_bob;
            }
            FeatureCategory::TacticalStyle => {
                gp.tactical_auto_attack = def.tactical_auto_attack;
                gp.tactical_quickbars = def.tactical_quickbars;
                gp.tactical_swap_corners = def.tactical_swap_corners;
            }
            FeatureCategory::ActionStyle => {
                for rule in opts::ActionRule::ALL {
                    gp.set_action_rule(rule, def.action_rule(rule));
                }
                gp.action_ground_on_target = def.action_ground_on_target;
                gp.quick_cast_ground = def.quick_cast_ground;
                gp.action_double_tap_dodge = def.action_double_tap_dodge;
                gp.action_one_swing_per_press = def.action_one_swing_per_press;
                gp.action_one_shot_per_press = def.action_one_shot_per_press;
                gp.action_directional_swings = def.action_directional_swings;
                gp.action_blade_sweep = def.action_blade_sweep;
                gp.action_bar_style = def.action_bar_style;
                gp.action_reticle_opacity = def.action_reticle_opacity;
                gp.action_crosshair_always = def.action_crosshair_always;
                gp.action_interact_prompt = def.action_interact_prompt;
                gp.action_interact_covers = def.action_interact_covers;
                gp.action_minimal_hud = def.action_minimal_hud;
                gp.action_top_compass = def.action_top_compass;
            }
            FeatureCategory::LightsaberEffects => {
                gp.bolt_jolts = def.bolt_jolts;
                gp.round_bolts = def.round_bolts;
                let (gr, def) = (&mut gp.graphics, def.graphics);
                gr.saber_marks = def.saber_marks;
                gr.blaster_marks = def.blaster_marks;
                gr.saber_smear = def.saber_smear;
                gr.round_sabers = def.round_sabers;
                gr.dismemberment = def.dismemberment;
                gr.decapitation = def.decapitation;
                gr.animated_deaths = def.animated_deaths;
                gr.dismemberment_rate = def.dismemberment_rate;
            }
            FeatureCategory::VisualEffects => {
                gp.loot_beams = def.loot_beams;
                let (gr, def) = (&mut gp.graphics, def.graphics);
                gr.bending_grass = def.bending_grass;
                gr.cuttable_grass = def.cuttable_grass;
                gr.shoreline_foam = def.shoreline_foam;
                gr.more_effect_lights = def.more_effect_lights;
                gr.bolt_lights = def.bolt_lights;
                gr.hide_open_phase_walls = def.hide_open_phase_walls;
                gr.npc_cloth_simulation = def.npc_cloth_simulation;
                gr.conversation_cloth_simulation = def.conversation_cloth_simulation;
                sub.skin_normal_strength = def_sub.skin_normal_strength;
            }
            FeatureCategory::Interface => {
                self.draft.hud_style_profiles.clear();
                sub.above = def_sub.above;
                sub.background = def_sub.background;
                sub.scale = def_sub.scale;
                sub.speaker = def_sub.speaker;
            }
            // Its own page puts the icons back.
            FeatureCategory::Menubar => {}
            FeatureCategory::Gamepad => {
                gp.gamepad_menus = def.gamepad_menus;
                let (_, def_pad) = opts::defaults(self.draft.style);
                self.draft.pad_profile.look_speed = def_pad.look_speed;
                self.draft.pad_profile.dead_zone = def_pad.dead_zone;
            }
        }
    }

    /// Puts back what belongs to a played character, as `game` has it now.
    fn keep_character(&mut self, game: &crate::Game) {
        let live = &game.menu.gameplay;
        let gp = &mut self.draft.gameplay;
        gp.loadout = live.loadout;
        gp.discipline = live.discipline;
        gp.utilities = live.utilities;
        gp.god_mode = live.god_mode;
        gp.autoplay = live.autoplay;
        gp.set_rules(live.rules());
        self.original.player_model = game.menu.player;
        self.draft.player_model = game.menu.player;
    }

    /// The combat styles that the player gave another interface layout, by
    /// [`CombatStyle::key`], each with the layout or none of its own.
    fn changed_style_profiles(&self) -> Vec<(String, Option<String>)> {
        CombatStyle::ALL
            .into_iter()
            .map(CombatStyle::key)
            .filter_map(|style| {
                let now = self.draft.hud_style_profiles.get(&style);
                let changed = now != self.original.hud_style_profiles.get(&style);
                changed.then(|| (style, now.cloned()))
            })
            .collect()
    }

    /// Commits `draft` to live engine state and persists all settings files.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn apply(
        &mut self,
        commands: &mut Commands,
        overlay: &mut Overlay,
        game: &mut crate::Game,
        display: &mut Display,
        inventory: &mut inventory_ui::PlayerInventory,
    ) {
        if self.at_select {
            self.keep_character(game);
        }
        if self.draft.display != *display {
            self.draft.display.save();
            *display = self.draft.display.clone();
        }

        let style_changed = self.draft.style != game.style;
        if style_changed {
            crate::set_style(game, self.draft.style, true);
        }

        let gameplay_before = game.menu.gameplay;
        let kit_changed = self.draft.gameplay.loadout != gameplay_before.loadout
            || self.draft.gameplay.discipline != gameplay_before.discipline;
        let want_kit = (self.draft.gameplay.loadout, self.draft.gameplay.discipline);

        game.menu.gameplay = self.draft.gameplay;
        if kit_changed {
            // Keep the previous loadout/discipline while routing through `choose_kit`
            // so origin compatibility, stealth clearing, per-style gear/outfit/bar
            // swapping, and combat/casting lock warnings match the HUD path.
            game.menu.gameplay.loadout = gameplay_before.loadout;
            game.menu.gameplay.discipline = gameplay_before.discipline;
            game.menu.gameplay.utilities = gameplay_before.utilities;
            if let Some(reason) = super::super::commands::kit_locked(game) {
                super::super::commands::warn_player(overlay, reason);
            } else {
                super::super::commands::choose_kit(
                    commands, overlay, game, inventory, want_kit, false,
                );
            }
            self.draft.gameplay.loadout = game.menu.gameplay.loadout;
            self.draft.gameplay.discipline = game.menu.gameplay.discipline;
            self.draft.gameplay.utilities = game.menu.gameplay.utilities;
        } else if self.draft.gameplay.abilities_by_level != gameplay_before.abilities_by_level {
            // The kit is put on again, with fewer or more abilities.
            if let Some(reason) = super::super::commands::kit_locked(game) {
                super::super::commands::warn_player(overlay, reason);
                game.menu.gameplay.abilities_by_level = gameplay_before.abilities_by_level;
                self.draft.gameplay.abilities_by_level = gameplay_before.abilities_by_level;
            } else {
                commands.insert_resource(crate::LoadoutRequest);
            }
        }

        // The action style's switches reach the simulation here.
        crate::config::apply_action_rules(game);

        if let Some(me) = game.world.units.iter_mut().find(|u| u.id == viewer::PLAYER) {
            me.god_mode = game.menu.gameplay.god_mode;
            if me.god_mode {
                me.hp = me.max_hp;
            }
        }
        if !game.menu.gameplay.autoplay {
            game.movement = (0.0, 0.0);
        }
        if game.menu.gameplay != gameplay_before {
            crate::config::save_gameplay(game);
        }
        if game.menu.gameplay.rules() != gameplay_before.rules() {
            crate::charselect::save_loadouts(game);
        }

        if self.draft.player_model != self.original.player_model {
            game.menu.player = self.draft.player_model;
            commands.insert_resource(crate::PlayerModelRequest);
        }

        // The interface has to know the style first: the presets and the scale
        // below are for the style that the player gets now.
        super::super::tactical_layout::follow(overlay, game);
        if self.draft.hud_profile != self.original.hud_profile {
            game.menu.hud_shared_profile = self.draft.hud_profile;
            if let Some(name) = self.draft.hud_profiles.get(self.draft.hud_profile) {
                overlay.thread.choose_preset(None, Some(name.clone()));
            }
        }
        for (style, name) in self.changed_style_profiles() {
            overlay.thread.choose_preset(Some(style), name);
        }
        game.menu
            .hud_style_profiles
            .clone_from(&self.draft.hud_style_profiles);

        if (self.draft.hud_scale - self.original.hud_scale).abs() > 1e-4 {
            game.menu.hud_scale = self.draft.hud_scale.clamp(0.5, 1.5);
            overlay
                .thread
                .set_scale(f64::from(game.menu.hud_scale_value()));
            crate::save_hud_scale(game.menu.hud_scale);
        }
        if std::mem::take(&mut self.draft.one_window_size) && !game.menu.window_sizes.is_empty() {
            game.menu.window_sizes.clear();
            crate::config::save_window_sizes(game);
        }
        overlay
            .thread
            .set_window_sizes(super::super::size_bar::movie_sizes(&game.menu));

        if self.draft.subtitle != game.menu.subtitle {
            game.menu.subtitle = self.draft.subtitle;
            crate::config::save_subtitles(game);
        }

        let kb_changed = !profiles_equal(&self.draft.kb_profile, &self.original.kb_profile);
        let pad_changed = !profiles_equal(&self.draft.pad_profile, &self.original.pad_profile);
        if style_changed {
            // `set_style` loaded the new style's own controls. Only what was
            // changed on the page goes on top of them.
            for (index, original, draft) in [
                (
                    KEYBOARD,
                    &self.original.kb_profile,
                    &mut self.draft.kb_profile,
                ),
                (PAD, &self.original.pad_profile, &mut self.draft.pad_profile),
            ] {
                if let Some(live) = game.mapper.profiles.get_mut(index) {
                    carry_profile_changes(original, draft, live);
                    *draft = live.clone();
                }
            }
            if kb_changed || pad_changed {
                crate::save_profiles(game);
            }
        } else if kb_changed || pad_changed {
            if game.mapper.profiles.len() > KEYBOARD {
                game.mapper.profiles[KEYBOARD] = self.draft.kb_profile.clone();
            }
            if game.mapper.profiles.len() > PAD {
                game.mapper.profiles[PAD] = self.draft.pad_profile.clone();
            }
            crate::save_profiles(game);
        }
        // Another style's controls may lack the ability wheel's key.
        crate::config::add_wheel_keys(game);
        if let Some(live) = game.mapper.profiles.get(KEYBOARD) {
            self.draft.kb_profile = live.clone();
        }
        if let Some(live) = game.mapper.profiles.get(PAD) {
            self.draft.pad_profile = live.clone();
        }

        for (id, kind) in &self.draft.custom_values {
            if self.original.custom_values.get(id) != Some(kind) {
                dispatch_custom_option_change(false, id, kind);
            }
        }

        self.original = self.draft.clone();
        self.dirty = false;
    }
}

// ---------------------------------------------------------------------------
// Keybindings: rows, dual-slot extraction, capture, conflict detection, reset
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
pub(crate) struct KeyBindRowDef {
    pub label: &'static str,
    pub kb_action: Action,
    pub pad_action: Action,
}

impl KeyBindRowDef {
    /// What the row binds on `kind`. The Classic and Tactical styles' gamepad
    /// reaches slots 5 to 12 through its second and third bars. The action
    /// style's gamepad has every slot on the main bar, as the keyboard does.
    pub(crate) fn action_for(self, kind: KeyBindProfileKind, style: CombatStyle) -> Action {
        match kind {
            KeyBindProfileKind::Gamepad if style != CombatStyle::Action => self.pad_action,
            _ => self.kb_action,
        }
    }
}

const fn kb_row(label: &'static str, action: Action) -> KeyBindRowDef {
    KeyBindRowDef {
        label,
        kb_action: action,
        pad_action: action,
    }
}

const fn slot_act(bar: u8, slot: u8) -> Action {
    Action::Slot { bar, slot }
}

const COMBAT_QUICKBAR_ROWS: &[KeyBindRowDef] = &[
    kb_row("Attack (hold)", Action::Attack),
    kb_row("Block or Aim (hold)", Action::Block),
    kb_row("Dodge", Action::Dodge),
    kb_row("Bash / Interrupt", Action::Bash),
    kb_row("Break Free", Action::BreakFree),
    kb_row("One-Button Rotation", Action::Rotation),
    kb_row("Bar Swap", Action::BarSwap),
    kb_row("Abilities 7 to 12 (hold)", Action::AbilityGroup),
    kb_row("Ability Wheel (hold)", Action::AbilityWheel),
    kb_row("Pause (Tactical)", Action::TacticalPause),
    kb_row("Cancel Last Action (Tactical)", Action::OrderCancel),
    kb_row("Cancel All Actions (Tactical)", Action::OrderClear),
    kb_row("Last Action First (Tactical)", Action::OrderFirst),
    kb_row("Selector Previous (Tactical)", Action::PickPrevious),
    kb_row("Selector Next (Tactical)", Action::PickNext),
    kb_row("Selector Card Left (Tactical)", Action::PickLeft),
    kb_row("Selector Card Right (Tactical)", Action::PickRight),
    kb_row("Selector Line Up (Tactical)", Action::PickUse),
    kb_row("Quickbar Slot 1", slot_act(0, 0)),
    kb_row("Quickbar Slot 2", slot_act(0, 1)),
    kb_row("Quickbar Slot 3", slot_act(0, 2)),
    kb_row("Quickbar Slot 4", slot_act(0, 3)),
    KeyBindRowDef {
        label: "Quickbar Slot 5",
        kb_action: slot_act(0, 4),
        pad_action: slot_act(1, 0),
    },
    KeyBindRowDef {
        label: "Quickbar Slot 6",
        kb_action: slot_act(0, 5),
        pad_action: slot_act(1, 1),
    },
    KeyBindRowDef {
        label: "Quickbar Slot 7",
        kb_action: slot_act(0, 6),
        pad_action: slot_act(1, 2),
    },
    KeyBindRowDef {
        label: "Quickbar Slot 8",
        kb_action: slot_act(0, 7),
        pad_action: slot_act(1, 3),
    },
    KeyBindRowDef {
        label: "Quickbar Slot 9",
        kb_action: slot_act(0, 8),
        pad_action: slot_act(2, 0),
    },
    KeyBindRowDef {
        label: "Quickbar Slot 10",
        kb_action: slot_act(0, 9),
        pad_action: slot_act(2, 1),
    },
    KeyBindRowDef {
        label: "Quickbar Slot 11",
        kb_action: slot_act(0, 10),
        pad_action: slot_act(2, 2),
    },
    KeyBindRowDef {
        label: "Quickbar Slot 12",
        kb_action: slot_act(0, 11),
        pad_action: slot_act(2, 3),
    },
];

const MOVEMENT_CAMERA_ROWS: &[KeyBindRowDef] = &[
    kb_row("Turn Left (hold)", Action::TurnLeft),
    kb_row("Turn Right (hold)", Action::TurnRight),
    kb_row("Strafe Left (hold)", Action::StrafeLeft),
    kb_row("Strafe Right (hold)", Action::StrafeRight),
    kb_row("Jump", Action::Jump),
    kb_row("Sprint", Action::Sprint),
    kb_row("Walk Toggle", Action::Walk),
    kb_row("Autorun", Action::AutoRun),
    kb_row("Take Cover", Action::TakeCover),
    kb_row("Action Camera Toggle", Action::ToggleActionCamera),
    kb_row("First Person View", Action::FirstPerson),
    kb_row("Reset Camera", Action::CameraReset),
    kb_row("Swap Shoulder", Action::SwapShoulder),
    kb_row("Free Cursor Toggle", Action::FreeCursor),
    kb_row("Hold Cursor", Action::ShowCursor),
    kb_row("Draw / Holster Weapon", Action::Holster),
    kb_row("Sit / Stand", Action::Sit),
];

const TARGETING_INTERFACE_ROWS: &[KeyBindRowDef] = &[
    kb_row("Interact", Action::Interact),
    kb_row("Lock Target", Action::LockTarget),
    kb_row("Target Next Enemy", Action::TargetNext),
    kb_row("Target Previous Enemy", Action::TargetPrevious),
    kb_row("Target Nearest Enemy", Action::TargetNearest),
    kb_row("Target Self", Action::TargetSelf),
    kb_row("Swap Focus Target", Action::FocusTarget),
    kb_row("Clear Target", Action::ClearTarget),
    kb_row("Hide / Show HUD", Action::ToggleHud),
];

/// Every window that a key or a button opens, in the order of the menu bar, and
/// the ring of windows.
fn menu_rows() -> &'static [KeyBindRowDef] {
    static ROWS: std::sync::OnceLock<Vec<KeyBindRowDef>> = std::sync::OnceLock::new();
    ROWS.get_or_init(|| {
        let mut rows = vec![
            kb_row("Game Menu", Action::Menu),
            kb_row("Inventory", Action::Inventory),
            kb_row("World Map", Action::Map),
            kb_row("Window Ring", Action::WindowRing),
        ];
        rows.extend(
            input::Window::ALL
                .iter()
                .map(|(window, _, label)| kb_row(label, Action::Window(*window))),
        );
        rows
    })
}

pub(crate) fn keybind_rows(cat: KeyBindCategory) -> &'static [KeyBindRowDef] {
    match cat {
        KeyBindCategory::CombatQuickbar => COMBAT_QUICKBAR_ROWS,
        KeyBindCategory::MovementCamera => MOVEMENT_CAMERA_ROWS,
        KeyBindCategory::TargetingInterface => TARGETING_INTERFACE_ROWS,
        KeyBindCategory::Menus => menu_rows(),
    }
}

pub(crate) fn action_label(action: Action) -> String {
    for cat in KeyBindCategory::ALL {
        for row in keybind_rows(cat) {
            if row.kb_action == action || row.pad_action == action {
                return row.label.to_string();
            }
        }
    }
    action.to_text()
}

/// An action in a sentence. Some rows also say that their key is held.
pub(crate) fn action_name(action: Action) -> String {
    let label = action_label(action);
    label.strip_suffix(" (hold)").unwrap_or(&label).to_string()
}

/// Active keybind capture target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KeyBindCapture {
    pub profile: KeyBindProfileKind,
    pub action: Action,
    pub slot: usize,
    /// The press of a gamepad button that the player held down for longer. The
    /// game asks whether the action gets a hold of the button or a press of it.
    pub held: Option<Binding>,
}

fn sorted_bindings_for_action(profile: &Profile, action: Action) -> Vec<Binding> {
    let mut list: Vec<Binding> = profile
        .binds
        .iter()
        .filter(|(_, a)| **a == action)
        .map(|(b, _)| b.clone())
        .collect();
    list.sort_by_key(Binding::to_text);
    list
}

/// Extension trait for deterministic `Binding` sorting.
trait BindingSortExt {
    fn to_text(&self) -> String;
}

impl BindingSortExt for Binding {
    fn to_text(&self) -> String {
        format!("{}:{:?}", self.source.to_text(), self.when)
    }
}

/// Returns the deterministic `[Key 1, Key 2]` slots for `action` in `profile`.
pub(crate) fn action_slots(profile: &Profile, action: Action) -> [Option<Binding>; 2] {
    let list = sorted_bindings_for_action(profile, action);
    [list.first().cloned(), list.get(1).cloned()]
}

fn format_key_name(raw: &str) -> String {
    let mut parts = Vec::new();
    let mut rest = raw.strip_prefix(input::ALSO).unwrap_or(raw);
    while let Some((prefix, tail)) = rest.split_once('+') {
        parts.push(prefix.to_ascii_uppercase());
        rest = tail;
    }
    let base = if let Some(letter) = rest.strip_prefix("Key") {
        letter.to_string()
    } else if let Some(digit) = rest.strip_prefix("Digit") {
        digit.to_string()
    } else {
        match rest {
            "ShiftLeft" => "L-SHIFT".to_string(),
            "ShiftRight" => "R-SHIFT".to_string(),
            "ControlLeft" => "L-CTRL".to_string(),
            "ControlRight" => "R-CTRL".to_string(),
            "AltLeft" => "L-ALT".to_string(),
            "AltRight" => "R-ALT".to_string(),
            "Backquote" => "`".to_string(),
            "Minus" => "-".to_string(),
            "Equal" => "=".to_string(),
            "Slash" => "/".to_string(),
            "Space" => "SPACE".to_string(),
            other => other.to_ascii_uppercase(),
        }
    };
    parts.push(base);
    parts.join(" + ")
}

/// Formats a [`Binding`] for display inside a Key 1 / Key 2 pill. A button has
/// the name that is on the gamepad in use.
pub(crate) fn format_binding(b: &Binding) -> String {
    format_binding_on(symbols::family_in_words(), b)
}

fn format_binding_on(family: Family, b: &Binding) -> String {
    let name = |button| match &*symbols::name(family, button) {
        // Between two names these would look like the sign that joins them.
        "+" => "PLUS".to_string(),
        "-" => "MINUS".to_string(),
        name => name.to_uppercase(),
    };
    let mut out = String::new();
    for (held, button) in [
        (b.when.lt, PadButton::LeftTrigger),
        (b.when.rt, PadButton::RightTrigger),
        (b.when.lb, PadButton::LeftBumper),
        (b.when.rb, PadButton::RightBumper),
    ] {
        if held {
            out.push_str(&name(button));
            out.push_str(" + ");
        }
    }
    if matches!(b.source, Source::PadHold(_)) {
        out.insert_str(0, "HOLD ");
    }
    let src = match &b.source {
        Source::Key(k) => format_key_name(k),
        Source::Mouse(btn) => match btn {
            0 => "MOUSE 1".to_string(),
            1 => "MOUSE 2".to_string(),
            2 => "MOUSE 3".to_string(),
            n => format!("MOUSE {}", n + 1),
        },
        Source::Pad(button) | Source::PadHold(button) => name(*button),
    };
    out.push_str(&src);
    out
}

/// Converts a Bevy `KeyCode` and held modifiers into an `input::Binding`.
/// Returns `None` for bare modifier keys so pressing a modifier does not end
/// keybind capture before the main key is pressed.
pub(crate) fn capture_key_binding(
    key: KeyCode,
    shift: bool,
    alt: bool,
    ctrl: bool,
) -> Option<Binding> {
    if matches!(
        key,
        KeyCode::ShiftLeft
            | KeyCode::ShiftRight
            | KeyCode::AltLeft
            | KeyCode::AltRight
            | KeyCode::ControlLeft
            | KeyCode::ControlRight
            | KeyCode::SuperLeft
            | KeyCode::SuperRight
    ) {
        return None;
    }
    let mut name = String::new();
    if ctrl {
        name.push_str("Ctrl+");
    }
    if alt {
        name.push_str("Alt+");
    }
    if shift {
        name.push_str("Shift+");
    }
    name.push_str(&format!("{key:?}"));
    Some(Binding {
        source: Source::Key(name),
        when: Modifiers::default(),
    })
}

/// Converts a Bevy `MouseButton` into an `input::Binding`.
pub(crate) fn capture_mouse_binding(button: MouseButton) -> Option<Binding> {
    let idx = match button {
        MouseButton::Left => 0,
        MouseButton::Right => 1,
        MouseButton::Middle => 2,
        MouseButton::Back => 3,
        MouseButton::Forward => 4,
        MouseButton::Other(n) => u8::try_from(n).ok()?,
    };
    Some(Binding {
        source: Source::Mouse(idx),
        when: Modifiers::default(),
    })
}

/// Converts a Bevy `GamepadButton` and trigger modifiers into an `input::Binding`.
pub(crate) fn capture_pad_binding(button: GamepadButton, when: Modifiers) -> Option<Binding> {
    let pad = match button {
        GamepadButton::South => PadButton::South,
        GamepadButton::East => PadButton::East,
        GamepadButton::West => PadButton::West,
        GamepadButton::North => PadButton::North,
        GamepadButton::LeftTrigger => PadButton::LeftBumper,
        GamepadButton::RightTrigger => PadButton::RightBumper,
        GamepadButton::LeftTrigger2 => PadButton::LeftTrigger,
        GamepadButton::RightTrigger2 => PadButton::RightTrigger,
        GamepadButton::Select => PadButton::Select,
        GamepadButton::Start => PadButton::Start,
        GamepadButton::LeftThumb => PadButton::LeftStick,
        GamepadButton::RightThumb => PadButton::RightStick,
        GamepadButton::DPadUp => PadButton::DPadUp,
        GamepadButton::DPadDown => PadButton::DPadDown,
        GamepadButton::DPadLeft => PadButton::DPadLeft,
        GamepadButton::DPadRight => PadButton::DPadRight,
        _ => return None,
    };
    Some(Binding {
        source: Source::Pad(pad),
        when,
    })
}

/// Whether the Start button leaves this capture. On the gamepad's rows Game Menu
/// and Window Ring it is bound instead, because those are what it does.
pub(crate) fn start_cancels(capture: &KeyBindCapture) -> bool {
    let own = [Action::Menu, Action::WindowRing].contains(&capture.action);
    capture.profile == KeyBindProfileKind::KeyboardMouse || !own
}

/// Converts a gamepad press into a binding of `profile`. `held` is every
/// trigger and bumper that is down, and only the ones the profile uses as
/// modifiers stay in the binding. Pressing such a modifier alone gives `None`,
/// so the player can hold it and then press the button they want.
pub(crate) fn capture_pad_chord(
    profile: &Profile,
    button: GamepadButton,
    held: Modifiers,
) -> Option<Binding> {
    let used = profile.chord_triggers;
    let modifier = match button {
        GamepadButton::LeftTrigger2 => used.lt,
        GamepadButton::RightTrigger2 => used.rt,
        GamepadButton::LeftTrigger => used.lb,
        GamepadButton::RightTrigger => used.rb,
        _ => false,
    };
    let mut binding = capture_pad_binding(button, held)?;
    binding.when = profile.chord_for(&binding.source, held);
    // A trigger that is a modifier is never its own.
    match button {
        GamepadButton::LeftTrigger2 => binding.when.lt = false,
        GamepadButton::RightTrigger2 => binding.when.rt = false,
        _ => {}
    }
    (!modifier || binding.when != Modifiers::NONE).then_some(binding)
}

/// The bumpers and triggers that are down on any of the gamepads.
pub(crate) fn held_on<'a>(pads: impl IntoIterator<Item = &'a Gamepad>) -> Modifiers {
    let pads: Vec<_> = pads.into_iter().collect();
    let down = |button| pads.iter().any(|pad| pad.pressed(button));
    Modifiers {
        lt: down(GamepadButton::LeftTrigger2),
        rt: down(GamepadButton::RightTrigger2),
        lb: down(GamepadButton::LeftTrigger),
        rb: down(GamepadButton::RightTrigger),
    }
}

/// How long the player holds a gamepad button for an action before the game
/// asks whether a hold or a press is meant, in seconds.
pub(crate) const ASKS_AFTER: f32 = 0.5;

/// A gamepad button that the player gave to an action.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Caught {
    /// The press of the button, with what was held for it.
    pub press: Binding,
    /// The button was down for [`ASKS_AFTER`], so a hold can be meant.
    pub long: bool,
}

/// Waits for the gamepad button that the player gives to an action. A button
/// counts when it comes up, or as soon as it has been down for [`ASKS_AFTER`].
#[derive(Debug, Clone, Default)]
pub(crate) struct PadCatch {
    down: Option<PadDown>,
}

#[derive(Debug, Clone)]
struct PadDown {
    button: GamepadButton,
    /// `None` for a bumper or a trigger that is used for chords and was
    /// pressed by itself. The player may hold it for another button, so it
    /// only counts when it comes up.
    press: Option<Binding>,
    seconds: f32,
}

impl PadCatch {
    /// Works out one frame. `held` is what is down now, and `seconds` the time
    /// since the last frame.
    pub(crate) fn step(
        &mut self,
        changes: &ButtonChanges,
        held: Modifiers,
        profile: &Profile,
        seconds: f32,
    ) -> Option<Caught> {
        let pressed = changes.down.iter();
        let pressed = pressed.map(|b| (*b, capture_pad_chord(profile, *b, held)));
        // A bumper that goes down together with another button is held for it.
        if let Some((button, press)) = pressed.max_by_key(|(_, press)| press.is_some()) {
            self.down = Some(PadDown {
                button,
                press,
                seconds: 0.0,
            });
        } else if let Some(down) = &mut self.down {
            down.seconds += seconds;
        }
        let down = self.down.as_ref()?;
        let long = down.seconds >= ASKS_AFTER;
        let up = changes.up.contains(&down.button);
        if !up && !(long && down.press.is_some()) {
            return None;
        }
        let down = self.down.take()?;
        let alone = || capture_pad_binding(down.button, Modifiers::NONE);
        let press = down.press.or_else(alone)?;
        Some(Caught { press, long })
    }
}

/// The hold of the button that `press` is a press of, for `action`. A press of
/// it can start another action that lasts for as long as the button is down.
/// That leaves no room for a hold, and the error names that action.
pub(crate) fn hold_for(
    profile: &Profile,
    action: Action,
    press: &Binding,
) -> Result<Binding, Action> {
    match profile.binds.get(press) {
        Some(other) if *other != action && other.lasts() => Err(*other),
        _ => press.held().ok_or(action),
    }
}

/// Why `action` cannot have `binding`. `own` has the default controls of the
/// combat style. An action can always get a button back that it has there.
fn refusal(binding: &Binding, action: Action, own: Option<&Profile>) -> Option<String> {
    if binding.source == Source::Key("Escape".to_string()) && binding.when == Modifiers::default() {
        return Some("Escape is reserved for closing menus.".to_string());
    }
    // In the ability wheel's edit mode these two buttons save or throw away
    // the quick keys' buttons. A quick key can have them only together with
    // another button, such as LB.
    let (Source::Pad(button) | Source::PadHold(button)) = &binding.source else {
        return None;
    };
    let alone = SAVE_AND_BACK.contains(button) && binding.when == Modifiers::NONE;
    let default = own.is_some_and(|own| own.binds.get(binding) == Some(&action));
    (alone && !default && matches!(action, Action::Slot { .. }))
        .then(|| format!("A quickbar slot cannot have {} by itself.", save_or_back()))
}

/// The two gamepad buttons that no quick key can have by themselves.
const SAVE_AND_BACK: [PadButton; 2] = [PadButton::South, PadButton::East];

/// What they are called, such as "A or B".
pub(crate) fn save_or_back() -> String {
    SAVE_AND_BACK
        .map(|button| symbols::source_name(&Source::Pad(button)))
        .join(" or ")
}

/// What a new binding changed.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Rebound {
    /// The binding that the action has now.
    pub now: Binding,
    /// The actions that had to give it up.
    pub gone: Vec<Action>,
    /// What the first of them got for it, which is the action's old binding.
    pub swapped: Option<Binding>,
    /// Why it did not get that.
    pub refused: Option<String>,
    /// The actions that had to make room for it there.
    pub pushed: Vec<Action>,
}

/// Gives `action` the binding `new` in place of `old`. The action that had
/// `new` gets `old` for it, so the two swap. It is an error to give an action
/// a binding that it cannot have. The ring of windows can share a gamepad
/// button ([`Profile::put`]).
pub(crate) fn rebind(
    profile: &mut Profile,
    action: Action,
    old: Option<&Binding>,
    new: Binding,
) -> Result<Rebound, String> {
    rebind_beside(profile, action, old, new, None)
}

/// [`rebind`] for a player whose combat style has the default controls `own`.
fn rebind_beside(
    profile: &mut Profile,
    action: Action,
    old: Option<&Binding>,
    new: Binding,
    own: Option<&Profile>,
) -> Result<Rebound, String> {
    if let Some(why) = refusal(&new, action, own) {
        return Err(why);
    }
    if let Some(old) = old {
        profile.binds.remove(old);
    }
    // An action that moves to the hold of its own button gives up the press.
    if let Source::PadHold(button) = new.source {
        let press = Binding {
            source: Source::Pad(button),
            when: new.when,
        };
        if profile.binds.get(&press) == Some(&action) {
            profile.binds.remove(&press);
        }
    }
    // A key that the player picks does that and nothing besides.
    let besides = match &new.source {
        Source::Key(key) => profile.binds.remove(&Binding {
            source: Source::Key(format!("{}{key}", input::ALSO)),
            when: new.when,
        }),
        _ => None,
    };
    let (now, mut gone) = profile.put(new, action);
    if gone.is_empty() {
        gone.extend(besides.filter(|prev| *prev != action));
    }
    let mut rebound = Rebound {
        now,
        gone,
        swapped: None,
        refused: None,
        pushed: vec![],
    };
    // Only the action of the button's tap gets the old one. The action of its
    // hold, if that had to go too, loses its binding.
    if let (Some(old), Some(other)) = (old, rebound.gone.first()) {
        rebound.refused = refusal(old, *other, own);
        if rebound.refused.is_none() {
            let (got, pushed) = profile.put(old.clone(), *other);
            (rebound.swapped, rebound.pushed) = (Some(got), pushed);
        }
    }
    Ok(rebound)
}

/// Assigns `new_binding` to `slot` (0 or 1) of `action` in `profile`, as
/// [`rebind`] does. `style` is the combat style that the profile belongs to.
/// Returns what the player should know: why it was not possible, or what
/// changed for other actions.
pub(crate) fn assign_keybind(
    profile: &mut Profile,
    style: CombatStyle,
    action: Action,
    slot: usize,
    new_binding: Binding,
) -> Option<String> {
    let old = sorted_bindings_for_action(profile, action)
        .get(slot)
        .cloned();
    let (_, own) = opts::defaults(style);
    let rebound = match rebind_beside(profile, action, old.as_ref(), new_binding, Some(&own)) {
        Ok(rebound) => rebound,
        Err(why) => return Some(why),
    };
    let now = format_binding(&rebound.now);
    let mut told = Vec::new();
    let mut gone = &rebound.gone[..];
    if let (Some(got), [first, rest @ ..]) = (&rebound.swapped, gone) {
        let (other, got) = (action_name(*first), format_binding(got));
        told.push(format!(
            "{now} was used by {other}. The two have swapped, so {other} uses {got} now."
        ));
        gone = rest;
    }
    let old = old.as_ref().map_or(String::new(), format_binding);
    for (binding, gone) in [(now, gone), (old, &rebound.pushed[..])] {
        if !gone.is_empty() {
            let gone: Vec<String> = gone.iter().map(|a| action_name(*a)).collect();
            told.push(format!(
                "{binding} was unbound from {}.",
                gone.join(" and ")
            ));
        }
    }
    told.extend(rebound.refused);
    (!told.is_empty()).then(|| told.join(" "))
}

/// What the gamepad's button for a quick key starts. `at` is the quick key's
/// number less one.
pub(crate) fn quick_key_action(at: usize, style: CombatStyle) -> Option<Action> {
    let rows = keybind_rows(KeyBindCategory::CombatQuickbar).iter();
    let mut actions = rows.map(|row| row.action_for(KeyBindProfileKind::Gamepad, style));
    actions.find(|action| match *action {
        Action::Slot { bar, slot } => quick_key_place(bar, slot) == at,
        _ => false,
    })
}

/// Clears `slot` (0 or 1) of `action` in `profile`.
pub(crate) fn clear_keybind_slot(profile: &mut Profile, action: Action, slot: usize) {
    let existing = sorted_bindings_for_action(profile, action);
    if let Some(b) = existing.get(slot) {
        profile.binds.remove(b);
    }
}

/// Restores all bindings for `action` in `profile` from `default_profile`.
pub(crate) fn reset_action_to_default(
    profile: &mut Profile,
    default_profile: &Profile,
    action: Action,
) {
    profile.binds.retain(|_, a| *a != action);
    for (b, a) in &default_profile.binds {
        if *a == action {
            profile.binds.insert(b.clone(), *a);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use flash_hud::options::{CustomOptionDef, OptionPageProvider, register_option_page_provider};

    use super::*;

    // The settings folder is one for the whole program, so every test that
    // moves it holds the same lock.
    use crate::flash::LIVE_STATE_LOCK as ENV_LOCK;

    fn temp_settings_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "openhero_prefs_model_{tag}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn snapshot_dirty_cancel_and_per_page_reset() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = temp_settings_dir("draft");
        let prev = std::env::var_os("OPENHERO_SETTINGS");
        unsafe { std::env::set_var("OPENHERO_SETTINGS", &dir) };

        let game = crate::config::new_game(false);
        let display = Display::default();
        let mut draft = PreferencesDraft::capture(&game, &display, None);
        assert!(!draft.dirty);

        // Mutate Graphics and Nameplates.
        draft.draft.gameplay.graphics.bloom = !draft.original.gameplay.graphics.bloom;
        draft.draft.gameplay.nameplate_show_self = !draft.original.gameplay.nameplate_show_self;
        draft.recompute_dirty();
        assert!(draft.dirty);

        // Resetting only the Graphics page keeps the Nameplates edit intact.
        draft.reset_page(
            &SidebarItem::Game(GameCategory::Graphics),
            KeyBindProfileKind::KeyboardMouse,
        );
        assert_eq!(
            draft.draft.gameplay.graphics.bloom,
            Gameplay::default().graphics.bloom
        );
        assert_ne!(
            draft.draft.gameplay.nameplate_show_self,
            draft.original.gameplay.nameplate_show_self
        );
        assert!(draft.dirty);

        // The Graphics page leaves the lightsaber effects alone, which have a
        // page of their own.
        let was = Gameplay::default();
        draft.draft.gameplay.graphics.saber_marks = !was.graphics.saber_marks;
        draft.draft.gameplay.graphics.blaster_marks = !was.graphics.blaster_marks;
        for (page, reset) in [
            (SidebarItem::Game(GameCategory::Graphics), false),
            (
                SidebarItem::Feature(FeatureCategory::LightsaberEffects),
                true,
            ),
        ] {
            draft.reset_page(&page, KeyBindProfileKind::KeyboardMouse);
            let now = draft.draft.gameplay.graphics;
            assert_eq!(now.saber_marks == was.graphics.saber_marks, reset);
            assert_eq!(now.blaster_marks == was.graphics.blaster_marks, reset);
        }

        // A page of OpenHero's own features resets only itself.
        draft.draft.gameplay.tactical_swap_corners = !was.tactical_swap_corners;
        draft.draft.gameplay.random_flurry = !was.random_flurry;
        draft.reset_page(
            &SidebarItem::Feature(FeatureCategory::TacticalStyle),
            KeyBindProfileKind::KeyboardMouse,
        );
        let now = draft.draft.gameplay;
        assert_eq!(now.tactical_swap_corners, was.tactical_swap_corners);
        assert_ne!(now.random_flurry, was.random_flurry);

        // Cancel reverts everything back to original.
        draft.cancel();
        assert!(!draft.dirty);
        assert_eq!(draft.draft, draft.original);

        // The cloth switches keep the quality preset, and the shader switch
        // turns it to Custom.
        use super::super::{BoolId, get_bool, toggle_bool};
        let preset = draft.draft.gameplay.graphics.preset;
        for id in [BoolId::NpcCloth, BoolId::ConversationCloth] {
            let before = get_bool(&draft.draft, &id);
            toggle_bool(&mut draft.draft, &id);
            assert_eq!(get_bool(&draft.draft, &id), !before);
            assert_eq!(draft.draft.gameplay.graphics.preset, preset);
        }
        let before = get_bool(&draft.draft, &BoolId::MinspecShaders);
        toggle_bool(&mut draft.draft, &BoolId::MinspecShaders);
        assert_eq!(get_bool(&draft.draft, &BoolId::MinspecShaders), !before);
        assert_eq!(draft.draft.gameplay.graphics.preset_name(), "Custom");

        // The Combat Style list offers every style and takes the one chosen.
        use super::super::{DropdownId, dropdown_options, select_dropdown};
        for (at, style) in CombatStyle::ALL.into_iter().enumerate() {
            select_dropdown(&mut draft.draft, &DropdownId::CombatStyle, at, None);
            assert_eq!(draft.draft.style, style);
            let (shown, names) = dropdown_options(&draft.draft, &DropdownId::CombatStyle, None);
            assert_eq!(names[shown], style.name());
        }

        match prev {
            Some(v) => unsafe { std::env::set_var("OPENHERO_SETTINGS", v) },
            None => unsafe { std::env::remove_var("OPENHERO_SETTINGS") },
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn keybind_dual_slots_conflict_detection_and_reset() {
        let default_kb = Profile::keyboard_mouse();
        let mut kb = default_kb.clone();

        // Jump starts with Space in slot 0.
        let jump_slots = action_slots(&kb, Action::Jump);
        assert_eq!(
            jump_slots[0],
            Some(Binding {
                source: Source::Key("Space".into()),
                when: Modifiers::default(),
            })
        );
        assert_eq!(jump_slots[1], None);

        // Assign KeyF (currently Interact) to Jump slot 1 -> reports conflict.
        let key_f = Binding {
            source: Source::Key("KeyF".into()),
            when: Modifiers::default(),
        };
        let warning = assign_keybind(
            &mut kb,
            CombatStyle::Classic,
            Action::Jump,
            1,
            key_f.clone(),
        );
        assert!(
            warning.as_deref().is_some_and(|w| w.contains("Interact")),
            "expected conflict warning naming Interact, got {warning:?}"
        );
        assert_eq!(kb.binds.get(&key_f), Some(&Action::Jump));
        assert_eq!(action_slots(&kb, Action::Interact), [None, None]);

        // Escape is reserved.
        let esc = Binding {
            source: Source::Key("Escape".into()),
            when: Modifiers::default(),
        };
        let esc_warn = assign_keybind(&mut kb, CombatStyle::Classic, Action::Jump, 0, esc);
        assert!(esc_warn.is_some());

        // Resetting Jump restores Space only and removes KeyF.
        reset_action_to_default(&mut kb, &default_kb, Action::Jump);
        let restored = action_slots(&kb, Action::Jump);
        assert_eq!(restored[0], jump_slots[0]);
        assert_eq!(restored[1], None);
    }

    #[test]
    fn strafing_and_turning_are_rebound_and_cleared_like_other_rows() {
        let default_kb = Profile::keyboard_mouse();
        let mut kb = default_kb.clone();
        let rows = keybind_rows(KeyBindCategory::MovementCamera);
        for (action, key) in [
            (Action::TurnLeft, "KeyA"),
            (Action::TurnRight, "KeyD"),
            (Action::StrafeLeft, "KeyQ"),
            (Action::StrafeRight, "KeyE"),
        ] {
            assert!(rows.iter().any(|r| r.kb_action == action), "{action:?}");
            let bound = action_slots(&kb, action)[0].clone().unwrap();
            assert_eq!(bound.source, Source::Key(key.into()));
        }
        // A key of another row swaps the two, and the note says so.
        let q = action_slots(&kb, Action::StrafeLeft)[0].clone().unwrap();
        let a = action_slots(&kb, Action::TurnLeft)[0].clone();
        let warning = assign_keybind(&mut kb, CombatStyle::Classic, Action::TurnLeft, 0, q);
        assert_eq!(
            warning.as_deref(),
            Some("Q was used by Strafe Left. The two have swapped, so Strafe Left uses A now.")
        );
        assert_eq!(action_slots(&kb, Action::StrafeLeft), [a, None]);
        clear_keybind_slot(&mut kb, Action::TurnRight, 0);
        assert_eq!(action_slots(&kb, Action::TurnRight), [None, None]);
        // The cleared rows stay clear after a save.
        let back = Profile::parse(&kb.to_text()).unwrap();
        assert!(profiles_equal(&back, &kb));
        for row in rows {
            reset_action_to_default(&mut kb, &default_kb, row.kb_action);
        }
        assert!(profiles_equal(&kb, &default_kb));
    }

    /// A tap of a gamepad button.
    fn pad_tap(button: PadButton) -> Binding {
        Binding {
            source: Source::Pad(button),
            when: Modifiers::NONE,
        }
    }

    #[test]
    fn a_button_counts_when_it_comes_up_or_when_it_was_down_for_longer() {
        use GamepadButton as B;
        let mut pad = opts::defaults(CombatStyle::Action).1;
        pad.chord_triggers = Modifiers::LB;
        let mut catch = PadCatch::default();
        // The buttons that go down and up, whether LB is down, and the time.
        let mut frame = |down: &[B], up: &[B], lb, seconds| {
            let (down, up) = (down.to_vec(), up.to_vec());
            let held = Modifiers {
                lb,
                ..Modifiers::NONE
            };
            catch.step(&ButtonChanges { down, up }, held, &pad, seconds)
        };
        let caught = |button, lb, long| {
            let when = Modifiers {
                lb,
                ..Modifiers::NONE
            };
            let press = capture_pad_binding(button, when).unwrap();
            Some(Caught { press, long })
        };
        // The press that began the wait comes up first.
        assert_eq!(frame(&[], &[B::South], false, 0.1), None);
        // A short press, also within one frame.
        assert_eq!(frame(&[B::West], &[], false, 0.1), None);
        assert_eq!(frame(&[], &[], false, 0.2), None);
        let short = caught(B::West, false, false);
        assert_eq!(frame(&[], &[B::West], false, 0.1), short);
        assert_eq!(frame(&[B::West], &[B::West], false, 0.1), short);
        // A longer one counts while the button is still down, and only once.
        assert_eq!(frame(&[B::West], &[], false, 0.1), None);
        assert_eq!(frame(&[], &[], false, 0.4), None);
        assert_eq!(frame(&[], &[], false, 0.2), caught(B::West, false, true));
        assert_eq!(frame(&[], &[], false, 1.0), None);
        assert_eq!(frame(&[], &[B::West], false, 0.1), None);
        // LB can be held for another button for as long as the player likes.
        assert_eq!(frame(&[B::LeftTrigger], &[], true, 0.1), None);
        assert_eq!(frame(&[], &[], true, 2.0), None);
        assert_eq!(frame(&[B::North], &[], true, 0.1), None);
        let chord = caught(B::North, true, false);
        assert_eq!(frame(&[], &[B::North], true, 0.1), chord);
        assert_eq!(frame(&[], &[B::LeftTrigger], false, 0.1), None);
        // By itself it counts when it comes up.
        for (seconds, long) in [(0.1, false), (0.8, true)] {
            assert_eq!(frame(&[B::LeftTrigger], &[], true, 0.1), None);
            assert_eq!(frame(&[], &[], true, seconds), None);
            let alone = caught(B::LeftTrigger, false, long);
            assert_eq!(frame(&[], &[B::LeftTrigger], false, 0.0), alone);
        }
        // Both in one frame are a chord.
        let both = [B::North, B::LeftTrigger];
        assert_eq!(frame(&both, &[], true, 0.1), None);
        assert_eq!(frame(&[], &both, false, 0.1), chord);
    }

    #[test]
    fn an_action_moves_to_the_hold_of_its_button_and_the_press_is_free() {
        let mut pad = opts::defaults(CombatStyle::Action).1;
        pad.binds.clear();
        let bumper = pad_tap(PadButton::RightBumper);
        let hold = bumper.held().unwrap();
        pad.binds.insert(bumper.clone(), Action::AbilityWheel);
        // The wheel stays open while its button is down, so its own press
        // would leave no room for the hold. Both keys of the row do the same.
        for slot in [0, 1] {
            let mut pad = pad.clone();
            assert_eq!(
                hold_for(&pad, Action::AbilityWheel, &bumper).as_ref(),
                Ok(&hold)
            );
            let note = assign_keybind(
                &mut pad,
                CombatStyle::Action,
                Action::AbilityWheel,
                slot,
                hold.clone(),
            );
            assert_eq!(note, None);
            assert_eq!(pad.binds.len(), 1);
            assert_eq!(pad.binds.get(&hold), Some(&Action::AbilityWheel));
            // The press can have another action, and the hold stays.
            let dodges = assign_keybind(
                &mut pad,
                CombatStyle::Action,
                Action::Dodge,
                0,
                bumper.clone(),
            );
            assert_eq!(dodges, None);
            assert_eq!(pad.binds.len(), 2);
            // One that lasts for as long as the button is down needs it alone.
            assert_eq!(hold_for(&pad, Action::Jump, &bumper).as_ref(), Ok(&hold));
            let note = assign_keybind(
                &mut pad,
                CombatStyle::Action,
                Action::Block,
                0,
                bumper.clone(),
            );
            assert!(note.is_some());
            assert_eq!(pad.binds.len(), 1);
            let other = Err(Action::Block);
            assert_eq!(hold_for(&pad, Action::Jump, &bumper), other);
        }
    }

    #[test]
    fn two_buttons_swap_and_a_and_b_alone_go_to_no_quick_key() {
        let quick = |slot| Action::Slot { bar: 0, slot };
        let mut pad = opts::defaults(CombatStyle::Action).1;
        pad.binds.clear();
        let [x, y, b] = [PadButton::West, PadButton::North, PadButton::East].map(pad_tap);
        for (binding, action) in [(&x, quick(0)), (&y, quick(1)), (&b, Action::Dodge)] {
            pad.binds.insert(binding.clone(), action);
        }
        // Quick key 1 takes the button of quick key 2, which gets X for it.
        let note = assign_keybind(&mut pad, CombatStyle::Action, quick(0), 0, y.clone()).unwrap();
        assert!(note.contains("Quickbar Slot 2 uses X now."), "{note}");
        assert_eq!(pad.binds[&y], quick(0));
        assert_eq!(pad.binds[&x], quick(1));
        // By themselves, A and B are for everything except a quick key.
        let before = pad.clone();
        let a = pad_tap(PadButton::South);
        for binding in [b.clone(), b.held().unwrap(), a] {
            let note = assign_keybind(&mut pad, CombatStyle::Action, quick(1), 0, binding).unwrap();
            assert_eq!(note, "A quickbar slot cannot have A or B by itself.");
            assert!(profiles_equal(&pad, &before));
        }
        // Dodge takes a quick key's button. That one does not get B for it.
        let note =
            assign_keybind(&mut pad, CombatStyle::Action, Action::Dodge, 0, x.clone()).unwrap();
        assert!(
            note.contains("X was unbound from Quickbar Slot 2."),
            "{note}"
        );
        assert!(note.contains("cannot have A or B"), "{note}");
        assert_eq!(pad.binds.len(), 2);
        assert_eq!(pad.binds[&x], Action::Dodge);
        // Any other action gets B.
        pad.binds.insert(b.clone(), Action::Jump);
        let note =
            assign_keybind(&mut pad, CombatStyle::Action, Action::Jump, 0, x.clone()).unwrap();
        assert!(note.contains("Dodge uses B now."), "{note}");
        assert_eq!(pad.binds[&b], Action::Dodge);
    }

    #[test]
    fn a_quick_key_can_have_a_and_b_with_a_bumper_and_its_own_default() {
        let quick = |slot| Action::Slot { bar: 0, slot };
        let style = CombatStyle::Action;
        let default = opts::defaults(style).1;
        let chord = |button, when| Binding {
            when,
            ..pad_tap(button)
        };
        // Every default of a quick key can be taken away and given back.
        let slots = default.binds.iter();
        let slots = slots.filter(|(_, action)| matches!(action, Action::Slot { .. }));
        for (binding, action) in slots {
            let mut pad = default.clone();
            pad.binds.remove(binding);
            let note = assign_keybind(&mut pad, style, *action, 0, binding.clone());
            assert_eq!(note, None, "{binding:?}");
            assert_eq!(pad.binds.get(binding), Some(action));
        }
        // A bumper with A or B can go to any other quick key, also as a hold.
        let a = chord(PadButton::South, Modifiers::LB);
        let b = chord(PadButton::East, Modifiers::RB);
        for binding in [a.clone(), b.clone(), a.held().unwrap()] {
            let mut pad = default.clone();
            assign_keybind(&mut pad, style, quick(0), 0, binding.clone());
            assert_eq!(pad.binds.get(&binding), Some(&quick(0)));
        }
        // Two quick keys swap such chords.
        let mut pad = default.clone();
        let (had_a, had_b) = (pad.binds[&a], pad.binds[&b]);
        let rebound = rebind(&mut pad, had_a, Some(&a), b.clone()).unwrap();
        assert_eq!(rebound.refused, None);
        assert_eq!((pad.binds[&a], pad.binds[&b]), (had_b, had_a));
        // B alone is the default of the third quick key and of no other.
        let alone = pad_tap(PadButton::East);
        assert_eq!(default.binds[&alone], quick(2));
        let note = assign_keybind(&mut pad, style, quick(1), 0, alone.clone()).unwrap();
        assert!(note.contains("cannot have A or B by itself"), "{note}");
        // In the classic style A alone is the first quick key's.
        let a = pad_tap(PadButton::South);
        for (style, refused) in [(CombatStyle::Classic, false), (CombatStyle::Action, true)] {
            let mut pad = opts::defaults(style).1;
            pad.binds.clear();
            let note = assign_keybind(&mut pad, style, quick(0), 0, a.clone());
            assert_eq!(note.is_some(), refused, "{style:?}");
        }
    }

    #[test]
    fn a_swap_says_when_the_ring_of_windows_loses_its_hold() {
        // Blocking lasts, so its button has no room for a hold.
        let mut pad = opts::defaults(CombatStyle::Action).1;
        pad.binds.clear();
        let [x, rb] = [PadButton::West, PadButton::RightBumper].map(pad_tap);
        pad.binds.insert(x.clone(), Action::Jump);
        pad.binds.insert(x.held().unwrap(), Action::WindowRing);
        pad.binds.insert(rb.clone(), Action::Block);
        let rebound = rebind(&mut pad, Action::Jump, Some(&x), rb.clone()).unwrap();
        assert_eq!(rebound.gone, [Action::Block]);
        assert_eq!(rebound.swapped, Some(x.clone()));
        assert_eq!(rebound.pushed, [Action::WindowRing]);
        assert_eq!(pad.binds.len(), 2);
        assert_eq!(
            (pad.binds[&rb], pad.binds[&x]),
            (Action::Jump, Action::Block)
        );
    }

    #[test]
    fn every_style_knows_the_gamepads_twelve_quick_keys() {
        for style in CombatStyle::ALL {
            for at in 0..12 {
                let action = quick_key_action(at, style);
                assert!(
                    matches!(action, Some(Action::Slot { .. })),
                    "{style:?} {at}"
                );
            }
            assert_eq!(quick_key_action(12, style), None);
        }
        let second_bar = Some(Action::Slot { bar: 1, slot: 0 });
        assert_eq!(quick_key_action(4, CombatStyle::Classic), second_bar);
    }

    struct DummyProvider {
        flag: AtomicBool,
    }

    impl OptionPageProvider for DummyProvider {
        fn id_prefix(&self) -> &str {
            "test_addon_pref_"
        }

        fn pages(&self) -> Vec<CustomOptionPage> {
            vec![CustomOptionPage {
                tab: "Addons".to_string(),
                page: "Addon Settings".to_string(),
                options: vec![CustomOptionDef {
                    id: "test_addon_pref_enabled".to_string(),
                    name: "Enable Addon Feature".to_string(),
                    tip: "Test tooltip".to_string(),
                    kind: OptionControlKind::Bool {
                        default_val: false,
                        current_val: self.flag.load(Ordering::Relaxed),
                    },
                }],
            }]
        }

        fn on_option_change(&self, pre_change: bool, id: &str, value: &Value) -> bool {
            if pre_change || id != "test_addon_pref_enabled" {
                return pre_change;
            }
            if let Value::Bool(b) = value {
                self.flag.store(*b, Ordering::Relaxed);
                return true;
            }
            false
        }
    }

    #[test]
    fn option_page_provider_routes_under_addons_tab() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let provider = Arc::new(DummyProvider {
            flag: AtomicBool::new(false),
        });
        register_option_page_provider(provider.clone());

        let pages = load_custom_pages();
        let addons_items = sidebar_items(PrefsTab::Addons, &pages);
        assert!(addons_items.contains(&SidebarItem::AddonsInstalled));
        let mut headings: Vec<_> = addons_items.iter().map(|i| i.heading()).collect();
        headings.dedup();
        assert_eq!(
            headings,
            [
                Some("OPENHERO FEATURES"),
                Some("ADDON SETTINGS"),
                Some("ADDONS")
            ]
        );
        assert!(addons_items.contains(&SidebarItem::CustomPage {
            tab: "Addons".to_string(),
            page: "Addon Settings".to_string(),
        }));

        let ok = dispatch_custom_option_change(
            false,
            "test_addon_pref_enabled",
            &OptionControlKind::Bool {
                default_val: false,
                current_val: true,
            },
        );
        assert!(ok);
        assert!(provider.flag.load(Ordering::Relaxed));
    }

    #[test]
    fn character_select_leaves_the_characters_own_settings_alone() {
        with_settings("select", |_| {
            let mut game = crate::config::new_game(false);
            game.menu.gameplay.loadout = 1;
            game.menu.gameplay.discipline = 1;
            game.menu.gameplay.god_mode = true;
            game.menu.player = 2;
            let mut d = draft_of(&game);
            d.at_select = true;
            d.draft.gameplay.sim_pop = 2;
            let testing = SidebarItem::Game(GameCategory::Testing);
            d.reset_page(&testing, KeyBindProfileKind::KeyboardMouse);
            let kept = (d.draft.gameplay.loadout, d.draft.gameplay.discipline);
            assert_eq!(kept, (1, 1));
            assert!(d.draft.gameplay.god_mode);
            assert_eq!(d.draft.player_model, 2);
            assert_eq!(
                d.draft.gameplay.sim_pop,
                Gameplay::default().sim_pop,
                "the other settings still reset"
            );

            // Even a change that got into the draft is not applied.
            d.draft.gameplay.loadout = 0;
            d.draft.gameplay.autoplay = true;
            d.draft.player_model = 0;
            d.draft.gameplay.loot_beams = !game.menu.gameplay.loot_beams;
            let wanted = d.draft.gameplay.loot_beams;
            d.keep_character(&game);
            assert_eq!(d.draft.gameplay.loadout, 1);
            assert!(!d.draft.gameplay.autoplay);
            assert_eq!(d.draft.player_model, d.original.player_model);
            assert_eq!(d.draft.gameplay.loot_beams, wanted);

            // In the world the page resets them.
            d.at_select = false;
            d.reset_page(&testing, KeyBindProfileKind::KeyboardMouse);
            assert_eq!(d.draft.gameplay.loadout, Gameplay::default().loadout);
            assert!(!d.draft.gameplay.god_mode);
        });
    }

    #[test]
    fn character_select_leaves_a_characters_difficulty_alone() {
        use input::options::{Difficulty, Rules};
        with_settings("select-rules", |_| {
            let mut game = crate::config::new_game(false);
            let hard = Rules::new(Difficulty::Hard, false);
            game.menu.gameplay.set_rules(hard);
            let mut d = draft_of(&game);
            d.at_select = true;
            let combat = SidebarItem::Feature(FeatureCategory::Combat);
            d.reset_page(&combat, KeyBindProfileKind::KeyboardMouse);
            assert_eq!(d.draft.gameplay.rules(), hard);
            d.draft.gameplay.set_difficulty(Difficulty::Story);
            d.keep_character(&game);
            assert_eq!(d.draft.gameplay.rules(), hard);
            // In the world the page belongs to the character being played.
            d.at_select = false;
            d.reset_page(&combat, KeyBindProfileKind::KeyboardMouse);
            assert_eq!(d.draft.gameplay.rules(), Rules::default());
        });
    }

    #[test]
    fn the_replies_settings_belong_to_the_user_interface_page() {
        use super::super::{BoolId, get_bool, toggle_bool};
        with_settings("reply-settings", |_| {
            let mut d = draft_of(&crate::config::new_game(false));
            let (highlight, signs) = (BoolId::ReplyHighlight, BoolId::ReplySigns);
            // The player has to ask for the gold words. SWTOR's signs are there.
            assert!(!get_bool(&d.draft, &highlight) && get_bool(&d.draft, &signs));
            toggle_bool(&mut d.draft, &highlight);
            toggle_bool(&mut d.draft, &signs);
            assert!(d.draft.gameplay.reply_highlight && !d.draft.gameplay.reply_signs);
            let page = SidebarItem::Game(GameCategory::UserInterface);
            d.reset_page(&page, KeyBindProfileKind::KeyboardMouse);
            assert!(!get_bool(&d.draft, &highlight) && get_bool(&d.draft, &signs));
        });
    }

    #[test]
    fn a_new_combat_style_keeps_its_own_keys() {
        let (classic, _) = opts::defaults(CombatStyle::Classic);
        let (action, _) = opts::defaults(CombatStyle::Action);
        assert_ne!(classic.binds, action.binds);
        let mut draft = classic.clone();
        draft.mouse_speed += 0.5;
        let added = capture_key_binding(KeyCode::F12, false, false, true).unwrap();
        draft.binds.insert(added.clone(), Action::Sit);

        let mut live = action.clone();
        carry_profile_changes(&classic, &draft, &mut live);
        let mut expected = action.clone();
        expected.mouse_speed = draft.mouse_speed;
        expected.binds.insert(added, Action::Sit);
        assert!(profiles_equal(&live, &expected));

        // With nothing changed, the new style's controls stay as they are.
        let mut untouched = action.clone();
        carry_profile_changes(&classic, &classic, &mut untouched);
        assert!(profiles_equal(&untouched, &action));
    }

    #[test]
    fn every_tactical_control_has_a_key_binding_row() {
        let (keys, pad) = opts::defaults(CombatStyle::Tactical);
        for action in [
            Action::TacticalPause,
            Action::OrderCancel,
            Action::OrderClear,
            Action::OrderFirst,
            Action::PickPrevious,
            Action::PickNext,
            Action::PickLeft,
            Action::PickRight,
            Action::PickUse,
        ] {
            assert!(
                KeyBindCategory::ALL
                    .iter()
                    .any(|c| keybind_rows(*c).iter().any(|r| r.kb_action == action)),
                "{action:?} has no row"
            );
            assert!(action_slots(&keys, action)[0].is_some(), "{action:?}");
        }
        assert!(action_slots(&pad, Action::TacticalPause)[0].is_some());
    }

    /// Runs `test` with an empty settings folder of its own.
    fn with_settings(tag: &str, test: impl FnOnce(&std::path::Path)) {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = temp_settings_dir(tag);
        let prev = std::env::var_os("OPENHERO_SETTINGS");
        unsafe { std::env::set_var("OPENHERO_SETTINGS", &dir) };
        test(&dir);
        match prev {
            Some(v) => unsafe { std::env::set_var("OPENHERO_SETTINGS", v) },
            None => unsafe { std::env::remove_var("OPENHERO_SETTINGS") },
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn draft_of(game: &crate::Game) -> PreferencesDraft {
        PreferencesDraft::capture(game, &Display::default(), None)
    }

    #[test]
    fn the_preset_list_sets_the_rules_and_shows_custom_for_others() {
        use super::super::{BoolId, DropdownId, dropdown_options, select_dropdown, toggle_bool};
        use opts::ActionRule;
        with_settings("presets", |_| {
            let mut s = draft_of(&crate::config::new_game(false)).draft;
            let list = DropdownId::ActionPreset;
            let (shown, names) = dropdown_options(&s, &list, None);
            assert_eq!(shown, 0);
            assert_eq!(
                names,
                ["Action camera", "Action camera with all extras", "Custom"]
            );
            select_dropdown(&mut s, &list, 1, None);
            assert_eq!(dropdown_options(&s, &list, None).0, 1);
            for rule in ActionRule::ALL {
                let on = rule != ActionRule::Headshots;
                assert_eq!(s.gameplay.action_rule(rule), on, "{rule:?}");
            }
            toggle_bool(&mut s, &BoolId::ActionRule(ActionRule::Headshots));
            assert_eq!(dropdown_options(&s, &list, None).0, 2);
            // Picking Custom keeps the player's own choice.
            let before = s.gameplay;
            select_dropdown(&mut s, &list, 2, None);
            assert_eq!(s.gameplay, before);
            select_dropdown(&mut s, &list, 0, None);
            assert_eq!(dropdown_options(&s, &list, None).0, 0);
        });
    }

    #[test]
    fn each_combat_style_can_have_its_own_layout() {
        use super::super::{DropdownId, dropdown_options, select_dropdown};
        with_settings("style_layouts", |_| {
            let mut game = crate::config::new_game(false);
            game.menu.hud_profiles = ["Default", "Retro Interface", "Mine"]
                .map(String::from)
                .into();
            game.menu.hud_profile = 0;
            game.menu.hud_shared_profile = 2;
            let mine = ("action".to_string(), "mine".to_string());
            game.menu.hud_style_profiles.extend([mine]);
            let mut draft = draft_of(&game);
            let list = DropdownId::StyleProfile;
            let (classic, action, tactical) = (
                list(CombatStyle::Classic),
                list(CombatStyle::Action),
                list(CombatStyle::Tactical),
            );
            let shown = |draft: &PreferencesDraft, id: &DropdownId| {
                let (at, names) = dropdown_options(&draft.draft, id, None);
                names[at].clone()
            };
            assert_eq!(shown(&draft, &DropdownId::HudProfile), "Mine");
            assert_eq!(shown(&draft, &classic), "Same as HUD Layout Profile");
            assert_eq!(shown(&draft, &action), "Mine");
            assert_eq!(shown(&draft, &tactical), "Tactical Default");
            assert!(draft.changed_style_profiles().is_empty());

            // Only the tactical style's list has its two default presets.
            for (id, defaults) in [(&classic, 0), (&action, 0), (&tactical, 2)] {
                let (_, names) = dropdown_options(&draft.draft, id, None);
                let found = names.iter().filter(|n| n.starts_with("Tactical"));
                assert_eq!(found.count(), defaults);
                assert_eq!(names.last().unwrap(), "Mine");
            }
            select_dropdown(&mut draft.draft, &tactical, 1, None);
            assert!(draft.draft.gameplay.tactical_swap_corners);
            assert_eq!(shown(&draft, &tactical), "Tactical Default Swapped");
            select_dropdown(&mut draft.draft, &tactical, 3, None);
            assert_eq!(shown(&draft, &tactical), "Retro Interface");
            select_dropdown(&mut draft.draft, &action, 0, None);
            let changed = [
                ("action".to_string(), None),
                ("tactical".to_string(), Some("Retro Interface".to_string())),
            ];
            assert_eq!(draft.changed_style_profiles(), changed);
            draft.recompute_dirty();
            assert!(draft.dirty);
            draft.reset_page(
                &SidebarItem::Feature(FeatureCategory::Interface),
                KeyBindProfileKind::KeyboardMouse,
            );
            assert!(draft.draft.hud_style_profiles.is_empty());
            assert_eq!(shown(&draft, &tactical), "Tactical Default Swapped");

            // A layout that is gone is named, and stays chosen.
            let gone = ("classic".to_string(), "Old".to_string());
            draft.draft.hud_style_profiles.extend([gone]);
            assert_eq!(shown(&draft, &classic), "Old (missing)");
            let (at, _) = dropdown_options(&draft.draft, &classic, None);
            select_dropdown(&mut draft.draft, &classic, at, None);
            assert_eq!(draft.draft.hud_style_profiles["classic"], "Old");
        });
    }

    #[test]
    fn every_rule_checkbox_reaches_the_simulation() {
        use super::super::{BoolId, get_bool, toggle_bool};
        use opts::ActionRule;
        let in_sim = |r: sim::Rules, rule: ActionRule| match rule {
            ActionRule::Dodge => r.dodge,
            ActionRule::Block => r.block,
            ActionRule::LightHeavy => r.light_heavy,
            ActionRule::Bash => r.bash,
            ActionRule::BreakFree => r.break_free,
            ActionRule::OffBalance => r.off_balance,
            ActionRule::Sprint => r.sprint,
            ActionRule::FreeAim => r.free_aim,
            ActionRule::AimBonus => r.aim_bonus,
            ActionRule::Headshots => r.headshots,
        };
        with_settings("rules", |_| {
            let mut game = crate::config::new_game(false);
            crate::set_style(&mut game, CombatStyle::Action, false);
            let mut s = draft_of(&game).draft;
            for rule in ActionRule::ALL {
                let id = BoolId::ActionRule(rule);
                let before = get_bool(&s, &id);
                toggle_bool(&mut s, &id);
                assert_eq!(get_bool(&s, &id), !before, "{rule:?}");
                assert_eq!(s.gameplay.action_rule(rule), !before, "{rule:?}");
                // `apply` does the same two steps.
                game.menu.gameplay = s.gameplay;
                crate::config::apply_action_rules(&mut game);
                assert_eq!(in_sim(game.world.rules, rule), !before, "{rule:?}");
            }
            // The other styles use none of them.
            crate::set_style(&mut game, CombatStyle::Classic, false);
            assert_eq!(game.world.rules, sim::Rules::default());
        });
    }

    #[test]
    fn the_new_switches_toggle_and_reset_with_their_pages() {
        use super::super::{BoolId, get_bool, toggle_bool};
        with_settings("switches", |_| {
            let mut draft = draft_of(&crate::config::new_game(false));
            let was = draft.draft.gameplay;
            let action = SidebarItem::Feature(FeatureCategory::ActionStyle);
            let combat = SidebarItem::Feature(FeatureCategory::Combat);
            let kind = KeyBindProfileKind::KeyboardMouse;
            for id in [
                BoolId::ActionGroundOnTarget,
                BoolId::AbilityWheel,
                BoolId::AbilityWheelSlow,
            ] {
                let before = get_bool(&draft.draft, &id);
                toggle_bool(&mut draft.draft, &id);
                assert_eq!(get_bool(&draft.draft, &id), !before, "{id:?}");
            }
            assert!(draft.draft.kb_profile.has_action(Action::AbilityWheel));
            draft
                .draft
                .gameplay
                .set_action_preset(opts::ActionPreset::AllExtras);
            // The Action Style page leaves the ability wheel alone.
            draft.reset_page(&action, kind);
            let now = draft.draft.gameplay;
            assert_eq!(now.action_preset(), opts::ActionPreset::Camera);
            assert!(!now.action_ground_on_target);
            assert_ne!(now.ability_wheel, was.ability_wheel);
            draft.reset_page(&combat, kind);
            assert_eq!(draft.draft.gameplay, was);

            assert!(was.loot_beams);
            toggle_bool(&mut draft.draft, &BoolId::LootBeams);
            assert!(!get_bool(&draft.draft, &BoolId::LootBeams));
            draft.reset_page(&SidebarItem::Feature(FeatureCategory::VisualEffects), kind);
            assert!(draft.draft.gameplay.loot_beams);
        });
    }

    #[test]
    fn dynamic_resolution_toggles_steps_and_resets_with_the_graphics_page() {
        use super::super::{
            BoolId, SliderId, format_slider, get_bool, get_slider, set_slider, step_slider,
            toggle_bool,
        };
        with_settings("dynamic_resolution", |_| {
            let mut draft = draft_of(&crate::config::new_game(false));
            let preset = draft.draft.gameplay.graphics.preset;
            let (switch, target) = (BoolId::DynamicResolution, SliderId::DynamicResolutionFps);
            assert!(!get_bool(&draft.draft, &switch));
            toggle_bool(&mut draft.draft, &switch);
            assert!(get_bool(&draft.draft, &switch));
            draft.recompute_dirty();
            assert!(draft.dirty);

            // The arrows go from Auto straight to 20 and back.
            let s = &mut draft.draft;
            assert_eq!(format_slider(&target, get_slider(s, &target)), "Auto");
            for (dir, stored) in [(1.0, 20), (1.0, 25), (-1.0, 20), (-1.0, 0), (-1.0, 0)] {
                step_slider(s, &target, dir);
                assert_eq!(s.gameplay.graphics.dynamic_resolution_fps, stored);
            }
            for (dragged, stored) in [(5.0, 0), (10.0, 20), (60.0, 60), (300.0, 240)] {
                set_slider(s, &target, dragged);
                assert_eq!(s.gameplay.graphics.dynamic_resolution_fps, stored);
            }
            assert_eq!(format_slider(&target, get_slider(s, &target)), "240 FPS");
            step_slider(s, &target, 1.0);
            assert_eq!(s.gameplay.graphics.dynamic_resolution_fps, 240);
            assert_eq!(s.gameplay.graphics.preset, preset);

            draft.reset_page(
                &SidebarItem::Game(GameCategory::Graphics),
                KeyBindProfileKind::KeyboardMouse,
            );
            let now = draft.draft.gameplay.graphics;
            assert!(!now.dynamic_resolution);
            assert_eq!(now.dynamic_resolution_fps, 0);
        });
    }

    #[test]
    fn the_five_enhancements_toggle_cancel_and_reset_with_the_visual_effects_page() {
        use super::super::{BoolId, get_bool, toggle_bool};
        let ids = [
            BoolId::BendingGrass,
            BoolId::CuttableGrass,
            BoolId::ShorelineFoam,
            BoolId::MoreEffectLights,
            BoolId::BoltLights,
        ];
        with_settings("enhancements", |_| {
            let mut draft = draft_of(&crate::config::new_game(false));
            let was = draft.draft.gameplay;
            for id in &ids {
                assert!(!get_bool(&draft.draft, id), "{id:?}");
                toggle_bool(&mut draft.draft, id);
                draft.recompute_dirty();
                assert!(draft.dirty, "{id:?}");
                for other in &ids {
                    assert_eq!(get_bool(&draft.draft, other), other == id, "{id:?}");
                }
                assert_eq!(draft.draft.gameplay.graphics.preset, was.graphics.preset);
                draft.cancel();
                assert!(!draft.dirty, "{id:?}");
                assert!(!get_bool(&draft.draft, id), "{id:?}");
            }

            for id in &ids {
                toggle_bool(&mut draft.draft, id);
            }
            // The other pages leave them alone.
            let kind = KeyBindProfileKind::KeyboardMouse;
            for page in [
                SidebarItem::Feature(FeatureCategory::LightsaberEffects),
                SidebarItem::Game(GameCategory::Graphics),
            ] {
                draft.reset_page(&page, kind);
                assert!(ids.iter().all(|id| get_bool(&draft.draft, id)), "{page:?}");
            }
            let page = SidebarItem::Feature(FeatureCategory::VisualEffects);
            draft.reset_page(&page, kind);
            assert!(!ids.iter().any(|id| get_bool(&draft.draft, id)));
        });
    }

    #[test]
    fn graphics_and_visual_effects_reset_only_their_own_settings() {
        use super::super::{BoolId, DropdownId, get_bool, select_dropdown, toggle_bool};
        let effects = [
            BoolId::BendingGrass,
            BoolId::CuttableGrass,
            BoolId::ShorelineFoam,
            BoolId::MoreEffectLights,
            BoolId::BoltLights,
            BoolId::HideOpenPhaseWalls,
            BoolId::NpcCloth,
            BoolId::ConversationCloth,
        ];
        let rendering = [
            BoolId::DynamicResolution,
            BoolId::SmoothShadows,
            BoolId::MinspecShaders,
            BoolId::ShowPerfOverlay,
            BoolId::GroundClutter,
            BoolId::ClothPhysics,
        ];
        let kind = KeyBindProfileKind::KeyboardMouse;
        with_settings("visual_effects", |_| {
            let mut draft = draft_of(&crate::config::new_game(false));
            let page = SidebarItem::Feature(FeatureCategory::VisualEffects);
            draft.reset_page(&SidebarItem::Game(GameCategory::Graphics), kind);
            draft.reset_page(&page, kind);
            let was = draft.draft.clone();
            let change = |draft: &mut PreferencesDraft| {
                for id in effects.iter().chain(&rendering) {
                    toggle_bool(&mut draft.draft, id);
                }
                select_dropdown(&mut draft.draft, &DropdownId::SkinNormalStrength, 1, None);
            };
            let is_default = |now: &PreferencesSnapshot, ids: &[BoolId]| {
                let same = ids
                    .iter()
                    .filter(|id| get_bool(now, id) == get_bool(&was, id));
                (same.count(), ids.len())
            };

            change(&mut draft);
            draft.reset_page(&SidebarItem::Game(GameCategory::Graphics), kind);
            assert_eq!(is_default(&draft.draft, &effects), (0, effects.len()));
            assert_eq!(draft.draft.subtitle.skin_normal_strength, 1);
            let (same, all) = is_default(&draft.draft, &rendering);
            assert_eq!(same, all);

            draft.draft = was.clone();
            change(&mut draft);
            draft.reset_page(&page, kind);
            let (same, all) = is_default(&draft.draft, &effects);
            assert_eq!(same, all);
            assert_eq!(
                draft.draft.subtitle.skin_normal_strength,
                was.subtitle.skin_normal_strength
            );
            assert_eq!(is_default(&draft.draft, &rendering), (0, rendering.len()));

            // A quality preset leaves the effects as they are.
            draft.draft = was.clone();
            change(&mut draft);
            for preset in 0..opts::GRAPHICS_PRESETS.len() {
                draft.draft.gameplay.apply_graphics_preset(preset);
                assert_eq!(is_default(&draft.draft, &effects), (0, effects.len()));
            }
        });
    }

    #[test]
    fn the_installed_addons_come_last_on_the_addons_tab() {
        let page = |tab: &str, page: &str| CustomOptionPage {
            tab: tab.to_string(),
            page: page.to_string(),
            options: Vec::new(),
        };
        let pages = [page("Addons", "Extra"), page("Game", "Elsewhere")];
        for pages in [&pages[..0], &pages[..]] {
            let items = sidebar_items(PrefsTab::Addons, pages);
            assert_eq!(items[0], SidebarItem::Feature(FeatureCategory::Combat));
            let at = |cat| {
                let item = SidebarItem::Feature(cat);
                items.iter().position(|i| *i == item).unwrap()
            };
            assert_eq!(
                at(FeatureCategory::VisualEffects),
                at(FeatureCategory::LightsaberEffects) + 1
            );
            assert_eq!(items.last(), Some(&SidebarItem::AddonsInstalled));
            // OpenHero's own pages, the one addon page, and the addons.
            let own = FeatureCategory::ALL.len();
            assert_eq!(items.len(), own + pages.len().min(1) + 1);
        }
    }

    #[test]
    fn every_option_goes_back_with_the_page_it_is_on() {
        use super::super::{BoolId, get_bool, toggle_bool};
        with_settings("moved", |_| {
            let game = crate::config::new_game(false);
            let mut d = draft_of(&game);
            d.draft.gameplay = Gameplay::default();
            for (id, page) in [
                (
                    BoolId::BoltJolts,
                    SidebarItem::Feature(FeatureCategory::LightsaberEffects),
                ),
                (
                    BoolId::RoundBolts,
                    SidebarItem::Feature(FeatureCategory::LightsaberEffects),
                ),
                (
                    BoolId::LootBeams,
                    SidebarItem::Feature(FeatureCategory::VisualEffects),
                ),
                (
                    BoolId::FlytextEnabled,
                    SidebarItem::Game(GameCategory::UserInterface),
                ),
                (
                    BoolId::NameplateAlwaysShow,
                    SidebarItem::Game(GameCategory::Nameplates),
                ),
                (
                    BoolId::NameplateEnemyHealthBar,
                    SidebarItem::Game(GameCategory::Nameplates),
                ),
                (
                    BoolId::NameplateFriendlyHealthBar,
                    SidebarItem::Game(GameCategory::Nameplates),
                ),
            ] {
                let was = get_bool(&d.draft, &id);
                toggle_bool(&mut d.draft, &id);
                for tab in PrefsTab::ALL {
                    for other in sidebar_items(tab, &[]).iter().filter(|i| **i != page) {
                        d.reset_page(other, KeyBindProfileKind::KeyboardMouse);
                        assert_ne!(get_bool(&d.draft, &id), was, "{id:?} on {other:?}");
                    }
                }
                d.reset_page(&page, KeyBindProfileKind::KeyboardMouse);
                assert_eq!(get_bool(&d.draft, &id), was, "{id:?}");
            }
        });
    }

    #[test]
    fn options_that_others_cancel_are_greyed_out() {
        use super::super::draw::{bash_works, tactical_bars_work};
        with_settings("cancelled", |_| {
            let mut s = draft_of(&crate::config::new_game(false)).draft;
            for profile in [&mut s.kb_profile, &mut s.pad_profile] {
                profile.binds.retain(|_, a| *a != Action::Bash);
            }
            s.gameplay.action_block = true;
            assert!(bash_works(&s));
            s.gameplay.action_block = false;
            assert!(!bash_works(&s), "no key and no blocking");
            s.kb_profile.bind(
                input::Source::Mouse(2),
                input::Modifiers::default(),
                Action::Bash,
            );
            assert!(bash_works(&s), "a key of its own");

            let key = |k: &str| input::Source::Key(k.into());
            for (profile, source) in [
                (&mut s.kb_profile, key("KeyT")),
                (
                    &mut s.pad_profile,
                    input::Source::Pad(input::PadButton::Select),
                ),
            ] {
                profile.bind(source, input::Modifiers::default(), Action::AbilityWheel);
            }
            s.gameplay.ability_wheel = false;
            assert!(tactical_bars_work(&s));
            s.gameplay.ability_wheel = true;
            assert!(!tactical_bars_work(&s), "the wheel hides them");
            s.kb_profile.binds.retain(|_, a| *a != Action::AbilityWheel);
            assert!(tactical_bars_work(&s), "the wheel has no key");
        });
    }

    #[test]
    fn off_balance_needs_a_heavy_attack_and_a_way_to_cause_it() {
        use super::super::draw::off_balance_works;
        let mut g = Gameplay::default();
        assert!(!off_balance_works(&g), "blocking alone");
        g.action_light_heavy = true;
        assert!(off_balance_works(&g));
        g.action_block = false;
        assert!(!off_balance_works(&g));
        g.action_bash = true;
        assert!(off_balance_works(&g));
    }

    #[test]
    fn a_first_switch_to_the_action_style_saves_the_plain_preset() {
        with_settings("style", |dir| {
            let mut game = crate::config::new_game(false);
            assert_eq!(game.style, CombatStyle::Classic);
            game.reticle_bloom = 0.5;
            game.cover_mark = Some(3);
            crate::set_style(&mut game, CombatStyle::Action, true);
            assert_eq!(
                game.world.rules,
                sim::Rules {
                    block: true,
                    dodge: true,
                    free_aim: true,
                    ..Default::default()
                }
            );
            assert_eq!(game.reticle_bloom, 0.0);
            assert_eq!(game.cover_mark, None);
            for ended in [
                play::Intent::Block(false),
                play::Intent::Aim(false),
                play::Intent::Sprint(false),
                play::Intent::HeavyChargeCancel,
            ] {
                assert!(game.queued.contains(&ended), "{ended:?}");
            }
            // The next start reads both files, and does not take the player
            // for one from before the rules had switches.
            assert_eq!(CombatStyle::saved(), CombatStyle::Action);
            let saved = std::fs::read_to_string(dir.join("gameplay.txt")).unwrap();
            assert!(saved.contains("action_block 1") && saved.contains("action_bash 0"));
            assert_eq!(
                crate::config::load_gameplay().action_preset(),
                opts::ActionPreset::Camera
            );
            // A player from before the switches has no rule in the file.
            std::fs::remove_file(dir.join("gameplay.txt")).unwrap();
            assert_eq!(
                crate::config::load_gameplay().action_preset(),
                opts::ActionPreset::AllExtras
            );
        });
    }

    #[test]
    fn the_action_gamepad_shows_every_slot_and_its_bumpers() {
        let (_, pad) = opts::defaults(CombatStyle::Action);
        let rows = keybind_rows(KeyBindCategory::CombatQuickbar);
        let slots: Vec<_> = rows
            .iter()
            .filter(|r| r.label.starts_with("Quickbar Slot"))
            .collect();
        assert_eq!(slots.len(), 12);
        for row in slots {
            let action = row.action_for(KeyBindProfileKind::Gamepad, CombatStyle::Action);
            assert!(action_slots(&pad, action)[0].is_some(), "{}", row.label);
        }
        let (_, classic) = opts::defaults(CombatStyle::Classic);
        let fifth = rows.iter().find(|r| r.label == "Quickbar Slot 5").unwrap();
        let action = fifth.action_for(KeyBindProfileKind::Gamepad, CombatStyle::Classic);
        assert_eq!(action, slot_act(1, 0));
        assert!(action_slots(&classic, action)[0].is_some());

        let held = Modifiers {
            lt: true,
            ..Modifiers::RB
        };
        let caught = capture_pad_chord(&pad, GamepadButton::West, held).unwrap();
        // The left trigger blocks here, so it is no modifier.
        assert_eq!(caught.when, Modifiers::RB);
        let on_xbox = |b: &Binding| format_binding_on(Family::Xbox, b);
        assert_eq!(on_xbox(&caught), "RB + X");
        assert_eq!(
            format_binding_on(Family::PlayStation, &caught),
            "R1 + SQUARE"
        );
        // A bumper alone waits for the button that goes with it.
        let alone = capture_pad_chord(&pad, GamepadButton::RightTrigger, Modifiers::RB);
        assert_eq!(alone, None);
        // The second bumper makes a chord with the first.
        let both = Modifiers {
            lb: true,
            ..Modifiers::RB
        };
        let caught = capture_pad_chord(&pad, GamepadButton::RightTrigger, both).unwrap();
        assert_eq!(on_xbox(&caught), "LB + RB");
        let caught = capture_pad_chord(&classic, GamepadButton::RightTrigger, Modifiers::RB);
        assert_eq!(on_xbox(&caught.unwrap()), "RB");
        let start = capture_pad_chord(&classic, GamepadButton::Start, Modifiers::NONE).unwrap();
        assert_eq!(on_xbox(&start), "MENU");
        assert_eq!(format_binding_on(Family::Nintendo, &start), "PLUS");
    }

    #[test]
    fn capture_key_binding_ignores_bare_modifiers_and_captures_chords() {
        for modifier in [
            KeyCode::ShiftLeft,
            KeyCode::ShiftRight,
            KeyCode::ControlLeft,
            KeyCode::ControlRight,
            KeyCode::AltLeft,
            KeyCode::AltRight,
            KeyCode::SuperLeft,
            KeyCode::SuperRight,
        ] {
            assert_eq!(capture_key_binding(modifier, true, false, false), None);
        }

        let ctrl_f = capture_key_binding(KeyCode::KeyF, false, false, true).unwrap();
        assert_eq!(ctrl_f.source, Source::Key("Ctrl+KeyF".to_string()));

        let alt_f = capture_key_binding(KeyCode::KeyF, false, true, false).unwrap();
        assert_eq!(alt_f.source, Source::Key("Alt+KeyF".to_string()));

        let shift_f = capture_key_binding(KeyCode::KeyF, true, false, false).unwrap();
        assert_eq!(shift_f.source, Source::Key("Shift+KeyF".to_string()));

        let combo = capture_key_binding(KeyCode::Digit1, true, false, true).unwrap();
        assert_eq!(combo.source, Source::Key("Ctrl+Shift+Digit1".to_string()));
    }

    #[test]
    fn the_pages_defaults_take_the_windows_own_sizes_too() {
        with_settings("window-sizes", |_| {
            let mut game = crate::config::new_game(false);
            game.menu.gameplay.menu_scale = 130;
            game.menu.gameplay.window_size_bars = true;
            let mut d = draft_of(&game);
            assert!(!d.draft.one_window_size && !d.dirty);
            let page = SidebarItem::Game(GameCategory::UserInterface);
            d.reset_page(&page, KeyBindProfileKind::KeyboardMouse);
            d.recompute_dirty();
            assert!(d.draft.one_window_size && d.dirty);
            assert_eq!(d.draft.gameplay.menu_scale, 0);
            assert!(!d.draft.gameplay.window_size_bars);
            d.cancel();
            assert!(!d.draft.one_window_size);
            assert!(d.draft.gameplay.window_size_bars);
        });
    }

    #[test]
    fn the_gamepad_menus_page_changes_and_resets_only_its_own_options() {
        use super::super::{
            BoolId, DropdownId, SliderId, dropdown_options, format_slider, get_bool, get_slider,
            select_dropdown, set_slider, step_slider, toggle_bool,
        };
        let kind = KeyBindProfileKind::Gamepad;
        with_settings("gamepad_menus", |_| {
            let mut draft = draft_of(&crate::config::new_game(false));
            let was = draft.draft.gameplay;
            assert_eq!(was.gamepad_menus, opts::GamepadMenus::default());
            for id in [
                BoolId::MenuFocus,
                BoolId::MenuSwapAAndB,
                BoolId::MenuHintBar,
                BoolId::ConversationHints,
            ] {
                let before = get_bool(&draft.draft, &id);
                toggle_bool(&mut draft.draft, &id);
                assert_eq!(get_bool(&draft.draft, &id), !before, "{id:?}");
            }
            for (id, up, lowest, highest, text) in [
                (SliderId::MenuRepeatDelay, 0.35, 0.1, 1.0, "1.00 seconds"),
                (SliderId::ButtonHoldTime, 0.35, 0.15, 0.35, "350 ms"),
                (SliderId::MenuRepeatSpeed, 11.0, 2.0, 30.0, "30 per second"),
                (SliderId::MenuPointerSpeed, 0.9, 0.2, 2.0, "200%"),
            ] {
                step_slider(&mut draft.draft, &id, 1.0);
                let now = get_slider(&draft.draft, &id);
                assert!((now - up).abs() < 1e-4, "{id:?}: {now}");
                set_slider(&mut draft.draft, &id, -50.0);
                assert_eq!(get_slider(&draft.draft, &id), lowest, "{id:?}");
                set_slider(&mut draft.draft, &id, 500.0);
                assert_eq!(get_slider(&draft.draft, &id), highest, "{id:?}");
                assert_eq!(format_slider(&id, highest), text);
            }
            for (at, symbols) in opts::PadSymbols::ALL.into_iter().enumerate() {
                select_dropdown(&mut draft.draft, &DropdownId::MenuSymbols, at, None);
                assert_eq!(draft.draft.gameplay.gamepad_menus.symbols, symbols);
                let (shown, names) = dropdown_options(&draft.draft, &DropdownId::MenuSymbols, None);
                assert_eq!(names[shown], symbols.name());
            }
            for (at, style) in opts::WindowRingStyle::ALL.into_iter().enumerate() {
                let id = DropdownId::MenuWindowRing;
                select_dropdown(&mut draft.draft, &id, at, None);
                assert_eq!(draft.draft.gameplay.gamepad_menus.window_ring, style);
                let (shown, names) = dropdown_options(&draft.draft, &id, None);
                assert_eq!(names[shown], style.name());
            }
            draft.recompute_dirty();
            assert!(draft.dirty);

            // No other page resets them, and nothing else has changed.
            let changed = draft.draft.gameplay.gamepad_menus;
            let page = SidebarItem::Feature(FeatureCategory::Gamepad);
            for tab in PrefsTab::ALL {
                for other in sidebar_items(tab, &[]).iter().filter(|i| **i != page) {
                    draft.reset_page(other, kind);
                    assert_eq!(draft.draft.gameplay.gamepad_menus, changed, "{other:?}");
                }
            }
            let mut expected = draft.draft.gameplay;
            expected.gamepad_menus = was.gamepad_menus;
            draft.reset_page(&page, kind);
            assert_eq!(draft.draft.gameplay, expected);
        });
    }

    #[test]
    fn every_window_action_has_one_key_binding_row() {
        let rows: Vec<_> = KeyBindCategory::ALL
            .into_iter()
            .flat_map(keybind_rows)
            .collect();
        let windows = input::Window::ALL
            .into_iter()
            .map(|(window, ..)| Action::Window(window));
        for action in windows.chain([Action::WindowRing]) {
            let mine: Vec<_> = rows.iter().filter(|r| r.kb_action == action).collect();
            assert_eq!(mine.len(), 1, "{action:?}");
            for style in CombatStyle::ALL {
                for kind in KeyBindProfileKind::ALL {
                    assert_eq!(mine[0].action_for(kind, style), action);
                }
                // The player chooses the button of a window, because no layout
                // has one. Only the ring has a button from the start.
                let (_, pad) = opts::defaults(style);
                let has = action == Action::WindowRing;
                assert_eq!(pad.has_action(action), has, "{style:?} {action:?}");
            }
        }
    }

    #[test]
    fn the_ring_moves_to_the_hold_of_the_button_the_player_presses() {
        let ring = Action::WindowRing;
        let on = |button| capture_pad_binding(button, Modifiers::NONE).unwrap();
        let on_xbox = |b: &Binding| format_binding_on(Family::Xbox, b);
        let shown = |pad: &Profile, action| {
            let slots = action_slots(pad, action);
            slots.map(|b| b.as_ref().map_or(String::new(), on_xbox))
        };
        let (_, default) = opts::defaults(CombatStyle::Action);
        let mut pad = default.clone();
        assert_eq!(shown(&pad, ring), ["HOLD MENU", ""]);

        // The camera stays on Select, so nothing was unbound.
        let select = on(GamepadButton::Select);
        assert_eq!(
            assign_keybind(&mut pad, CombatStyle::Action, ring, 0, select),
            None
        );
        assert_eq!(shown(&pad, ring), ["HOLD VIEW", ""]);
        assert_eq!(shown(&pad, Action::ToggleActionCamera)[0], "VIEW");
        assert_eq!(shown(&pad, Action::Menu)[0], "MENU");

        // Attacking takes the whole button, and the note names both actions.
        let start = on(GamepadButton::Start);
        assert_eq!(
            assign_keybind(&mut pad, CombatStyle::Action, ring, 1, start.clone()),
            None
        );
        assert_eq!(shown(&pad, ring), ["HOLD VIEW", "HOLD MENU"]);
        let note = assign_keybind(&mut pad, CombatStyle::Action, Action::Attack, 1, start);
        let note = note.unwrap();
        assert!(note.contains(" was unbound from Game Menu and Window Ring"));
        assert_eq!(shown(&pad, ring), ["HOLD VIEW", ""]);

        let mut chord = on(GamepadButton::DPadRight);
        chord.when = Modifiers::LB;
        chord.source = chord.held().unwrap().source;
        assert_eq!(on_xbox(&chord), "HOLD LB + D-PAD RIGHT");
        assert_eq!(
            format_binding_on(Family::PlayStation, &chord),
            "HOLD L1 + D-PAD RIGHT"
        );

        for action in [Action::Attack, Action::Menu, ring] {
            reset_action_to_default(&mut pad, &default, action);
        }
        assert_eq!(pad.binds, default.binds);
    }

    #[test]
    fn no_default_button_clears_the_answer_about_the_look() {
        with_settings("look_choice", |_| {
            let mut game = crate::config::new_game(false);
            game.menu.gameplay.look_answered();
            let mut draft = draft_of(&game);
            for tab in PrefsTab::ALL {
                for page in sidebar_items(tab, &[]) {
                    draft.reset_page(&page, KeyBindProfileKind::KeyboardMouse);
                    assert!(!draft.draft.gameplay.asks_for_look(), "{page:?}");
                }
            }
        });
    }
}
