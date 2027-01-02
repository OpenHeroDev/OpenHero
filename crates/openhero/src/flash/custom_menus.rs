//! Production custom Flash menus (`openhero_preferences`, `openhero_wardrobe`)
//! and `ModUiBridge` integration.

use std::collections::BTreeMap;

use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use flash_hud::Value;
use flash_hud::custom_menu::{CustomMenuEventKind, CustomMenuState, MenuAnchor};
use flash_hud::mod_script_api::{ModUiBridge, UiHostCommand};

use super::Overlay;
use super::docks::rust_frame_spec_at;
use super::game_windows::{ABILITIES_ID, ESCAPE_ID, VENDOR_ID};
use super::preferences_ui::{PREFERENCES_ID, frame_spec as preferences_frame_spec};
use super::wardrobe_ui::{WARDROBE_ID, frame_spec as wardrobe_frame_spec};
use super::window_frame::{RustFrameAnchor, RustFrameChrome, RustFrameSpec, RustWindowFrames};

pub(crate) const ADDONS_MENU_ID: &str = "openhero_addons";
pub(crate) const SAVE_GAME_ID: &str = "openhero_save_game";
pub(crate) const LOAD_GAME_ID: &str = "openhero_load_game";
pub(crate) const TRAVEL_ID: &str = "openhero_travel";
pub(crate) const SPAWNER_ID: &str = "openhero_spawner";

pub(crate) const SAVE_MENU_SIZE: [f32; 2] = [768.0, 728.0];
pub(crate) const TRAVEL_MENU_SIZE: [f32; 2] = [860.0, 620.0];
pub(crate) const SPAWNER_MENU_SIZE: [f32; 2] = [920.0, 680.0];

/// How much further the blue of a `DockedPanel` frame is from
/// [`super::docks::insets`] at the right and at the bottom than at the left, in
/// logical pixels.
const WIDER_EDGE: f32 = 6.0;

/// The inside of a `DockedPanel` frame with the same strip of blue at its left,
/// at its right and at its bottom. `place` is the inside that
/// [`super::docks::modern_window_dock_frac`] gives.
pub(crate) fn even_inside([left, top, right, bottom]: [f32; 4], stage: Vec2) -> [f32; 4] {
    [
        left,
        top,
        (right + WIDER_EDGE / stage.x.max(1.0)).min(1.0),
        (bottom + WIDER_EDGE / stage.y.max(1.0)).min(1.0),
    ]
}

/// The design size of the windows [`super::docks::panel_frame_size`] sizes.
fn panel_design(id: &str) -> Option<[f32; 2]> {
    match id {
        SAVE_GAME_ID | LOAD_GAME_ID => Some(SAVE_MENU_SIZE),
        TRAVEL_ID => Some(TRAVEL_MENU_SIZE),
        SPAWNER_ID => Some(SPAWNER_MENU_SIZE),
        WARDROBE_ID => Some(super::wardrobe_ui::SHELL_SIZE),
        _ => None,
    }
}

pub(crate) fn rust_frame_spec(id: &str, saved_position: Option<[f32; 2]>) -> Option<RustFrameSpec> {
    match id {
        PREFERENCES_ID => Some(preferences_frame_spec(saved_position)),
        WARDROBE_ID => Some(wardrobe_frame_spec(saved_position)),
        super::saber_bench::ID => Some(super::saber_bench::frame_spec(saved_position)),
        super::sheet_ui::CHARACTER_ID | super::sheet_ui::INVENTORY_ID => {
            super::sheet_ui::frame_spec(id, saved_position)
        }
        ESCAPE_ID | ABILITIES_ID | VENDOR_ID => {
            let mut spec = super::game_windows::frame_spec(id)?;
            if let Some([x, y]) = saved_position {
                spec.anchor = RustFrameAnchor::TopLeft(x, y);
            }
            Some(spec)
        }
        SAVE_GAME_ID => Some(rust_frame_spec_at(
            SAVE_GAME_ID,
            "SAVE GAME",
            RustFrameChrome::DockedPanel,
            SAVE_MENU_SIZE,
            saved_position,
        )),
        LOAD_GAME_ID => Some(rust_frame_spec_at(
            LOAD_GAME_ID,
            "LOAD GAME",
            RustFrameChrome::DockedPanel,
            SAVE_MENU_SIZE,
            saved_position,
        )),
        TRAVEL_ID => Some(rust_frame_spec_at(
            TRAVEL_ID,
            "SELECT MAP",
            RustFrameChrome::DockedPanel,
            TRAVEL_MENU_SIZE,
            saved_position,
        )),
        SPAWNER_ID => Some(rust_frame_spec_at(
            SPAWNER_ID,
            "SPAWN NPC",
            RustFrameChrome::DockedPanel,
            SPAWNER_MENU_SIZE,
            saved_position,
        )),
        _ => None,
    }
}

/// Registers built-in custom menubar entries in `flash_hud`'s global registry.
pub(crate) fn register_builtin_custom_menus() {
    flash_hud::menubar::register_custom_item(ADDONS_MENU_ID, "Addons", "options");
    if super::saber_bench::has_parts() {
        flash_hud::menubar::register_custom_item(
            super::saber_bench::ID,
            "Lightsaber Workbench",
            "character",
        );
    }
}

pub(crate) fn parse_moved_payload(payload: &Value) -> Option<[f32; 2]> {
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

/// Bevy resource holding production custom menu states, the mod UI script
/// bridge, and one-time initialization flags.
#[derive(Resource, Default)]
pub(crate) struct CustomMenusState {
    pub initialized: bool,
    pub docked_positions: BTreeMap<String, [f32; 2]>,
    pub mod_bridge: ModUiBridge,
}

const BUILTIN_DOCKED_IDS: [&str; 12] = [
    PREFERENCES_ID,
    WARDROBE_ID,
    super::saber_bench::ID,
    super::sheet_ui::CHARACTER_ID,
    super::sheet_ui::INVENTORY_ID,
    SAVE_GAME_ID,
    LOAD_GAME_ID,
    TRAVEL_ID,
    SPAWNER_ID,
    ESCAPE_ID,
    ABILITIES_ID,
    VENDOR_ID,
];

pub(crate) fn is_builtin_custom_menu(id: &str) -> bool {
    BUILTIN_DOCKED_IDS.contains(&id)
}

fn open_sound_for(id: &str) -> &'static str {
    match id {
        super::sheet_ui::CHARACTER_ID => "play_gui_interface_characterwindowopen",
        super::sheet_ui::INVENTORY_ID => "play_gui_interface_inventorywindowopen",
        ABILITIES_ID => "play_gui_interface_abilitieswindowopen",
        super::saber_bench::ID => "play_gui_interface_craftingwindowopen",
        _ => "play_gui_interface_generalwindowopen",
    }
}

/// Registers the built-in custom menus that are not registered yet.
pub(super) fn register_builtins(o: &mut Overlay) {
    ensure_registered(o, None);
}

fn ensure_registered(o: &mut Overlay, _state: Option<&CustomMenusState>) {
    for id in BUILTIN_DOCKED_IDS {
        o.windows.register_rust_frame(id, true, true);
    }
}

/// Toggles a built-in custom menu from the menubar or Escape menu.
pub(crate) fn toggle_builtin_menu(o: &mut Overlay, id: &str) {
    ensure_registered(o, None);
    super::close_escape_menu(o);
    o.windows.toggle(id, &o.thread);
}

/// Opens a built-in custom menu if it is not already open.
pub(crate) fn open_builtin_menu(o: &mut Overlay, id: &str) {
    ensure_registered(o, None);
    super::close_escape_menu(o);
    if !o.windows.is_open(id) {
        o.windows.toggle(id, &o.thread);
    } else {
        o.windows.set_focused(id, true);
    }
}

fn flush_mod_bridge_commands(o: &mut Overlay, bridge: &mut ModUiBridge) {
    for cmd in bridge.drain_commands() {
        match cmd {
            UiHostCommand::RegisterMenu { spec, .. } => {
                o.windows.register_custom_menu(spec, true);
            }
            UiHostCommand::OpenMenu { menu_id, spec, .. } => {
                o.windows.register_custom_menu(spec.clone(), true);
                o.thread.open_custom_menu(spec);
                o.windows
                    .set_custom_state(&menu_id, CustomMenuState::Mounted);
            }
            UiHostCommand::CloseMenu { menu_id, .. } => {
                o.thread.set_custom_menu_visible(&menu_id, false);
                o.windows
                    .set_custom_state(&menu_id, CustomMenuState::Hidden);
            }
            UiHostCommand::PatchMenu {
                menu_id, patches, ..
            } => {
                if o.windows.is_open(&menu_id) {
                    o.thread.patch_custom_menu(&menu_id, patches);
                }
            }
            UiHostCommand::UnmountMenu { menu_id, .. } => {
                o.thread.unmount_custom_menu(&menu_id);
                o.windows.unregister_custom_menu(&menu_id);
            }
        }
    }
}

/// Registers the built-in menus once, reconciles `WindowRegistry` <-> `RustWindowFrames`,
/// and drains custom menu events every frame.
pub(super) fn sync_and_drain(
    mut overlay: ResMut<Overlay>,
    mut state: ResMut<CustomMenusState>,
    mut rust_frames: ResMut<RustWindowFrames>,
    windows: Query<&Window, With<PrimaryWindow>>,
    game: Res<crate::Game>,
) {
    let o = &mut *overlay;
    if !state.initialized {
        state.initialized = true;
        ensure_registered(o, Some(&state));
        for id in BUILTIN_DOCKED_IDS {
            let pos = state.docked_positions.get(id).copied();
            if let Some(spec) = rust_frame_spec(id, pos) {
                rust_frames.register(spec);
            }
        }
    }

    for closed_id in rust_frames.drain_closed() {
        o.windows.set_open(&closed_id, false);
        crate::ui_sound::request("play_gui_interface_generalwindowclose");
    }

    for (moved_id, pos) in rust_frames.drain_moved() {
        state.docked_positions.insert(moved_id.clone(), pos);
        if o.windows.is_open(&moved_id) {
            o.windows.set_focused(&moved_id, true);
        }
    }

    for focused_id in rust_frames.drain_focused() {
        if o.windows.is_open(&focused_id) {
            o.windows.set_focused(&focused_id, true);
        }
    }

    let stage = windows
        .single()
        .map(|w| Vec2::new(w.width().max(1.0), w.height().max(1.0)))
        .unwrap_or_else(|_| Vec2::new(1920.0, 1080.0));
    for id in BUILTIN_DOCKED_IDS {
        let want = o.windows.is_open(id);
        let have = rust_frames.is_open(id);
        // The other windows size their frames themselves. This one's is set
        // before it opens too, so it opens centred.
        if want && let Some(design) = panel_design(id) {
            let wanted = game.menu.window_size(id);
            let (size, range) = super::docks::panel_frame_size(id, design, stage, wanted);
            rust_frames.fit(id, size, range, stage);
        }
        if want && !have {
            if rust_frames.outer_rect(id).is_none()
                && let Some(spec) = rust_frame_spec(id, state.docked_positions.get(id).copied())
            {
                rust_frames.register(spec);
            }
            rust_frames.open(id, stage);
            crate::ui_sound::request(open_sound_for(id));
        } else if !want && have {
            rust_frames.close(id);
            crate::ui_sound::request("play_gui_interface_generalwindowclose");
        }
    }

    flush_mod_bridge_commands(o, &mut state.mod_bridge);

    for ev in o.thread.drain_custom_menu_events() {
        if BUILTIN_DOCKED_IDS.contains(&ev.menu_id.as_str()) {
            continue;
        }

        // Generic handling for non-builtin (mod-registered) custom menus.
        let is_close = ev.kind == CustomMenuEventKind::Close || ev.widget_id == "chrome_close";
        if is_close && o.windows.custom_spec(&ev.menu_id).is_some() {
            o.thread.set_custom_menu_visible(&ev.menu_id, false);
            o.windows
                .set_custom_state(&ev.menu_id, CustomMenuState::Hidden);
        } else if ev.kind == CustomMenuEventKind::Moved
            && let Some([x, y]) = parse_moved_payload(&ev.payload)
        {
            if let Some(spec) = o.windows.custom_spec_mut(&ev.menu_id) {
                spec.anchor = MenuAnchor::top_left(x, y);
            }
            if o.windows.is_open(&ev.menu_id) {
                o.windows.set_focused(&ev.menu_id, true);
            }
        } else if o.windows.is_open(&ev.menu_id) {
            o.windows.set_focused(&ev.menu_id, true);
        }

        state.mod_bridge.dispatch_event(&ev);
        flush_mod_bridge_commands(o, &mut state.mod_bridge);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flash::{WindowRegistry, WindowSpec};
    use flash_hud::custom_menu::{MenuSpec, WindowChrome};

    fn test_shell_spec(id: &str) -> MenuSpec {
        MenuSpec {
            id: id.to_string(),
            title: id.to_string(),
            chrome: WindowChrome::ModernSmallWindow,
            size: [800.0, 600.0],
            anchor: MenuAnchor::centered(0.0, 0.0),
            draggable: true,
            modal: false,
            close_on_escape: true,
            cache_static_chrome: true,
            children: Vec::new(),
        }
    }

    #[test]
    fn ordered_escape_stack_closes_topmost_only() {
        let mut reg = WindowRegistry::default();
        reg.register_custom_menu(test_shell_spec(PREFERENCES_ID), true);
        reg.register_custom_menu(test_shell_spec(WARDROBE_ID), true);

        // Open inventory (shipped), then Preferences, then Wardrobe.
        reg.reconcile_shipped_escape("__shipped:inventory", true);
        reg.set_custom_state(PREFERENCES_ID, CustomMenuState::Mounted);
        reg.set_custom_state(WARDROBE_ID, CustomMenuState::Mounted);

        assert_eq!(
            reg.escape_stack(),
            &["__shipped:inventory", PREFERENCES_ID, WARDROBE_ID]
        );
        assert!(reg.any_custom_open_or_focused());

        // Focusing Preferences brings it to the top of the Escape stack.
        reg.set_focused(PREFERENCES_ID, true);
        assert_eq!(
            reg.escape_stack(),
            &["__shipped:inventory", WARDROBE_ID, PREFERENCES_ID]
        );

        // First Escape closes only Preferences.
        assert_eq!(reg.pop_topmost_escape().as_deref(), Some(PREFERENCES_ID));
        assert_eq!(
            reg.custom_state(PREFERENCES_ID),
            Some(CustomMenuState::Hidden)
        );
        assert!(!reg.is_open(PREFERENCES_ID));
        assert!(reg.is_open(WARDROBE_ID));

        // Second Escape closes only Wardrobe.
        assert_eq!(reg.pop_topmost_escape().as_deref(), Some(WARDROBE_ID));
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
            modal: false,
            is_custom: false,
            is_rust_frame: false,
            custom_state: None,
            custom_spec: None,
        });
        assert_eq!(reg.pop_topmost_escape(), None);
        assert!(reg.is_open("pinned_hud"));
        assert!(!reg.has_blocking_modal());
    }

    #[test]
    fn non_escapable_modal_custom_menu_blocks_escape() {
        let mut reg = WindowRegistry::default();
        let mut spec = test_shell_spec("blocking_modal");
        spec.modal = true;
        spec.close_on_escape = false;
        reg.register_custom_menu(spec, true);
        reg.set_custom_state("blocking_modal", CustomMenuState::Mounted);
        assert!(reg.has_blocking_modal());

        reg.set_custom_state("blocking_modal", CustomMenuState::Hidden);
        assert!(!reg.has_blocking_modal());
    }

    #[test]
    fn preferences_have_swtors_older_frame() {
        let spec = rust_frame_spec(PREFERENCES_ID, None).unwrap();
        assert_eq!(spec.id, PREFERENCES_ID);
        assert_eq!(spec.chrome, RustFrameChrome::Standard);
    }

    #[test]
    fn wardrobe_frame_spec_is_docked_panel() {
        let spec = wardrobe_frame_spec(None);
        assert_eq!(spec.id, WARDROBE_ID);
        assert_eq!(spec.chrome, RustFrameChrome::DockedPanel);
    }

    #[test]
    fn set_focused_on_closed_custom_menu_is_ignored() {
        let mut reg = WindowRegistry::default();
        reg.register_custom_menu(test_shell_spec(PREFERENCES_ID), true);
        reg.set_custom_state(PREFERENCES_ID, CustomMenuState::Mounted);
        reg.set_custom_state(PREFERENCES_ID, CustomMenuState::Hidden);
        assert!(!reg.any_custom_open_or_focused());

        reg.set_focused(PREFERENCES_ID, true);
        assert!(
            !reg.any_custom_open_or_focused(),
            "focusing a closed custom menu must not trap any_custom_open_or_focused"
        );
        assert!(reg.escape_stack().is_empty());
    }
}
