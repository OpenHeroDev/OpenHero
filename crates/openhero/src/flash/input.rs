//! Pointer hit-testing, hotkeys, and keyboard forwarding for the Flash HUD.

use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use flash_hud::Value;

/// Keys a test script presses (`press:L` in `OPENHERO_CHARSELECT_SCRIPT`),
/// taken as the keys themselves the next frame.
pub(crate) static SCRIPTED_KEYS: std::sync::Mutex<std::collections::BTreeSet<KeyCode>> =
    std::sync::Mutex::new(std::collections::BTreeSet::new());

/// Whether a test script pressed `key`, taking the press.
fn scripted(key: KeyCode) -> bool {
    SCRIPTED_KEYS.lock().is_ok_and(|mut k| k.remove(&key))
}

use super::panels_sync::{build_dialog, build_hotkeys, build_options, options_fingerprint};
use super::render::{SOLID_ALPHA, SharedHudGpuBridge};
use super::{
    Overlay, SavedProfiles, commands as hud_commands, flytext_ui, inventory_ui, menubar_ui,
};

/// tells the viewer's own mouse handling to leave them alone. The HUD
/// always gets the cursor's moves, so its buttons can light up and go dark.
/// While the cursor is hidden for mouse look, the HUD is told it left.
#[allow(clippy::too_many_arguments)]
pub(super) fn pointer(
    mut commands: Commands,
    mut overlay: ResMut<Overlay>,
    mut game: ResMut<crate::Game>,
    images: Res<Assets<Image>>,
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    wheel: Res<bevy::input::mouse::AccumulatedMouseScroll>,
    windows: Query<(&Window, &bevy::window::CursorOptions), With<PrimaryWindow>>,
    profiles: Option<Res<SavedProfiles>>,
    picker: Option<Res<viewer::chooser::Picker>>,
    // The enemy spawner's list while it is open (`EnemyList`, every enemy
    // record, is there from an area's load on and took the keys for good).
    enemy_list: Option<Res<crate::spawner::EnemyPicker>>,
    gpu_bridge: Res<SharedHudGpuBridge>,
    mut flytext: ResMut<flytext_ui::FlytextState>,
    mut inventory: ResMut<inventory_ui::PlayerInventory>,
    mut cmd_ctx: hud_commands::CommandContext,
) {
    let opts_hash = options_fingerprint(&game, &cmd_ctx.display);
    if overlay.last_options_hash != Some(opts_hash) {
        overlay.last_options_hash = Some(opts_hash);
        let window_size = windows
            .iter()
            .next()
            .map(|(w, _)| UVec2::new(w.physical_width(), w.physical_height()));
        let opts = build_options(&game, &cmd_ctx.display, window_size);
        if overlay.last_options.as_ref() != Some(&opts) {
            overlay.thread.set_options(opts.clone());
            overlay.last_options = Some(opts);
        }
    }
    let talk_active = game.talk.is_some();
    if talk_active || overlay.last_dialog_active {
        let dialog = build_dialog(&game);
        if overlay.last_dialog != dialog {
            overlay.thread.set_dialog(dialog.clone());
            overlay.last_dialog = dialog;
        }
        overlay.last_dialog_active = talk_active;
    }
    // A conversation's overlays load as it begins: once the HUD has heard
    // `onConversationStart`, the overlay window is told every overlay the
    // conversation can fade to, `initializeOverlayWindow(count, types...,
    // count, movies...)`, and loads them one after another, so the first
    // `Fade to Overlay` finds its movie ready.
    let preload = std::mem::take(&mut game.overlay_preload);
    if !preload.is_empty() {
        let count = Value::Number(preload.len() as f64);
        let mut args = vec![count.clone()];
        args.extend(preload.iter().map(|o| Value::Number(o.kind as f64)));
        args.push(count);
        args.extend(preload.iter().map(|o| Value::String(o.swf.clone())));
        overlay.thread.invoke("initializeOverlayWindow", args);
    }
    // Each `Fade to Overlay` then turns its overlay on, `onOverlayWindowEnabled
    // (type, priority, cinematic, fade time, movie)`, with the screen's own
    // priority and cinematic flag; `Fade from Overlay` turns it off,
    // `onOverlayWindowDisabled(type, fade time, callback)`.
    for request in std::mem::take(&mut game.overlay_requests) {
        let o = &request.overlay;
        if request.on {
            overlay.thread.invoke(
                "onOverlayWindowEnabled",
                vec![
                    Value::Number(o.kind as f64),
                    Value::Number(o.priority as f64),
                    Value::Bool(o.cinematic),
                    Value::Number(f64::from(request.seconds)),
                    Value::String(o.swf.clone()),
                ],
            );
        } else {
            overlay.thread.invoke(
                "onOverlayWindowDisabled",
                vec![
                    Value::Number(o.kind as f64),
                    Value::Number(f64::from(request.seconds)),
                    Value::Bool(false),
                ],
            );
        }
    }
    if overlay.hotkeys_dirty || game.flash_prefs_open || game.menu.open {
        overlay.hotkeys_dirty = false;
        let hotkeys = build_hotkeys(&game);
        for (i, hash) in hotkeys.iter().enumerate() {
            if overlay.last_hotkeys[i] != *hash {
                let key_name = format!("Quickslot{}", i + 1);
                overlay.thread.invoke(
                    &key_name,
                    vec![Value::String(hash.clone()), Value::String(key_name.clone())],
                );
                overlay.last_hotkeys[i] = hash.clone();
            }
        }
    }
    // A side choice: SWTOR's light or dark side flash and its sound
    // (`AlignmentDisplay`, opened on the reward's type).
    for light in std::mem::take(&mut game.alignment_flash) {
        let side = if light {
            flash_hud::dialog::ForceRewardType::LightSide
        } else {
            flash_hud::dialog::ForceRewardType::DarkSide
        };
        overlay.thread.invoke(
            "onForceAlignmentRewardChange",
            vec![Value::Number(f64::from(side as u8))],
        );
    }
    if game.talk.is_some() && keys.just_pressed(KeyCode::Space) {
        overlay.thread.skip_dialog(true);
    }
    let free_keys = game.talk.is_none()
        && !game.creating
        && !game.flash_prefs_open
        && !game.menu.open
        && picker.is_none()
        && enemy_list.is_none()
        && !overlay.typing()
        && !overlay.windows.any_custom_open_or_focused();
    // Keys a test script pressed while a field has the focus went to the
    // field, as typed ones do: none waits to run later.
    if overlay.typing()
        && let Ok(mut k) = SCRIPTED_KEYS.lock()
    {
        k.clear();
    }
    let kb_profile = &game.mapper.profiles[input::options::KEYBOARD];
    let action_just_pressed = |action: input::Action| -> bool {
        kb_profile.binds.iter().any(|(binding, &act)| {
            if act != action {
                return false;
            }
            let input::Source::Key(ref name) = binding.source else {
                return false;
            };
            keys.get_just_pressed().any(|k| format!("{k:?}") == *name)
        })
    };
    if free_keys {
        let schedule_sync = |overlay: &mut Overlay| {
            overlay.schedule_panel_sync();
        };
        if keys.just_pressed(KeyCode::KeyC) || scripted(KeyCode::KeyC) {
            overlay.char_sheet_open = !overlay.char_sheet_open;
            let open = overlay.char_sheet_open;
            overlay.sheet_opened |= open;
            overlay.open_panel("onChangedCharacterSheetEnabled", vec![Value::Bool(open)]);
            if let Some(ref mut vr) = cmd_ctx.virtual_room {
                if overlay.char_sheet_open {
                    vr.activate("rtt_csheet_pc", None, 1.0);
                } else {
                    vr.deactivate();
                }
            }
            if overlay.char_sheet_open {
                schedule_sync(&mut overlay);
            }
        }
        // B also opens the inventory, unless the key scheme gives B to
        // another action (the action scheme frees the cursor with it).
        let b_taken = kb_profile.binds.iter().any(|(binding, &act)| {
            act != input::Action::Inventory
                && matches!(&binding.source, input::Source::Key(name) if name == "KeyB")
        });
        if action_just_pressed(input::Action::Inventory)
            || (!b_taken && keys.just_pressed(KeyCode::KeyB))
            || scripted(KeyCode::KeyB)
        {
            overlay.inventory_open = !overlay.inventory_open;
            let open = overlay.inventory_open;
            overlay.open_panel("onChangedGuiInventoryEnabled", vec![Value::Bool(open)]);
            if overlay.inventory_open {
                schedule_sync(&mut overlay);
            }
        }
        if keys.just_pressed(KeyCode::KeyL) || scripted(KeyCode::KeyL) {
            overlay.mission_log_open = !overlay.mission_log_open;
            let open = overlay.mission_log_open;
            overlay.open_panel("onChangedMissionLogEnabled", vec![Value::Bool(open)]);
            if overlay.mission_log_open {
                schedule_sync(&mut overlay);
            }
        }
        if action_just_pressed(input::Action::Map)
            || keys.just_pressed(KeyCode::KeyM)
            || scripted(KeyCode::KeyM)
        {
            overlay.map_open = !overlay.map_open;
            let open = overlay.map_open;
            overlay.open_panel("showWorldMap", vec![Value::Bool(open)]);
            if overlay.map_open {
                schedule_sync(&mut overlay);
            }
        }
        if keys.just_pressed(KeyCode::KeyP) {
            overlay.abilities_open = !overlay.abilities_open;
            let open = overlay.abilities_open;
            overlay.open_panel("onChangedAbilityPageEnabled", vec![Value::Bool(open)]);
            if overlay.abilities_open {
                schedule_sync(&mut overlay);
            }
        }
        if keys.just_pressed(KeyCode::F9) {
            overlay.layout_editor_open = !overlay.layout_editor_open;
            overlay.thread.invoke(
                "asInvokeOnToggleEditMode",
                vec![Value::Bool(overlay.layout_editor_open)],
            );
        }
    }
    if keys.just_pressed(KeyCode::F10) {
        game.flash_prefs_open = !game.flash_prefs_open;
    }
    if overlay.prefs_open != game.flash_prefs_open {
        overlay.prefs_open = game.flash_prefs_open;
        overlay.thread.invoke(
            "onChangedPreferencesWindowEnabled",
            vec![Value::Bool(overlay.prefs_open)],
        );
    } else {
        let dock_open = overlay.thread.prefs_dock().open;
        if dock_open != overlay.dock_open {
            overlay.dock_open = dock_open;
            if dock_open != game.flash_prefs_open {
                game.flash_prefs_open = dock_open;
                overlay.prefs_open = dock_open;
            }
        }
    }
    let o = &mut *overlay;
    hud_commands::drain_hud_commands(
        &mut commands,
        o,
        &mut game,
        profiles.as_deref(),
        &mut flytext,
        &mut inventory,
        &mut cmd_ctx,
    );
    if o.world_drop_due.is_some_and(|t| std::time::Instant::now() >= t) {
        o.world_drop_due = None;
        // Still carrying: nobody answered the drop.
        if let Some((src, src_target)) = o.drag_source.take() {
            super::destroy::request(src_target, src, &inventory);
            o.thread.invoke("setDragger", vec![Value::Null]);
            o.thread.invoke("onGameClick", vec![]);
        }
    }
    if o.synthetic_mouse_until
        .is_some_and(|t| std::time::Instant::now() < t)
    {
        return;
    }
    let Ok((window, cursor)) = windows.single() else {
        return;
    };
    let sx = f64::from(o.size.0) / f64::from(window.width().max(1.0));
    let sy = f64::from(o.size.1) / f64::from(window.height().max(1.0));
    let at = window
        .cursor_position()
        .filter(|_| cursor.visible && o.shown)
        .map(|p| (f64::from(p.x) * sx, f64::from(p.y) * sy));
    let Some((x, y)) = at else {
        if o.cursor.take().is_some() {
            o.thread.mouse(flash_hud::Mouse::Leave);
        }
        o.held = false;
        game.hud_pointer = false;
        return;
    };
    let dock = o.thread.prefs_dock();
    let modal_open = o.modal_open();
    let in_menubar_dock = !modal_open
        && dock.open
        && dock.menubar_page_active
        && dock.rect.is_some_and(|[x0, y0, x1, y1]| {
            x >= f64::from(x0) && x <= f64::from(x1) && y >= f64::from(y0) && y <= f64::from(y1)
        });
    let in_issue_dock = !modal_open
        && dock.open
        && dock.testing_page_active
        && dock.rect.is_some_and(|rect| {
            let [x0, y0, x1, y1] = menubar_ui::issue_button_rect(rect, o.size);
            x >= f64::from(x0) && x <= f64::from(x1) && y >= f64::from(y0) && y <= f64::from(y1)
        });
    let in_char_select_play_dock = !modal_open
        && crate::charselect::active()
        && dock.char_select_play_rect.is_some_and(|raw| {
            let [x0, y0, x1, y1] = super::docks::char_select_play_dock_rect(raw, o.size);
            x >= f64::from(x0) && x <= f64::from(x1) && y >= f64::from(y0) && y <= f64::from(y1)
        });
    let nx = (x / f64::from(o.size.0.max(1))) as f32;
    let ny = (y / f64::from(o.size.1.max(1))) as f32;
    let in_modern_dock = !modal_open
        && [
            super::wardrobe_ui::WARDROBE_ID,
            super::custom_menus::SAVE_GAME_ID,
            super::custom_menus::LOAD_GAME_ID,
            super::custom_menus::TRAVEL_ID,
            super::custom_menus::SPAWNER_ID,
        ]
        .into_iter()
        .any(|id| o.windows.is_open(id) && super::docks::modern_window_covers(o, id, nx, ny));
    let in_dock =
        in_menubar_dock || in_issue_dock || in_char_select_play_dock || in_modern_dock;
    if in_dock && !o.held {
        if !mouse.pressed(MouseButton::Left)
            && !mouse.pressed(MouseButton::Right)
            && !mouse.pressed(MouseButton::Middle)
        {
            o.held = false;
        }
        if o.cursor.take().is_some() {
            o.thread.mouse(flash_hud::Mouse::Leave);
        }
        game.hud_pointer = true;
        return;
    }
    let cursor_moved = o.cursor != Some((x, y));
    if cursor_moved {
        o.thread.mouse(flash_hud::Mouse::Move { x, y });
        o.cursor = Some((x, y));
    }
    let using_shared_gpu = gpu_bridge.active.load(std::sync::atomic::Ordering::Relaxed);
    let solid = if using_shared_gpu {
        o.thread.cursor_over()
    } else {
        images.get(&o.image).is_some_and(|image| {
            let (w, h) = (image.width() as usize, image.height() as usize);
            let (px, py) = (x as usize, y as usize);
            px < w
                && py < h
                && image
                    .data
                    .as_ref()
                    .and_then(|d| d.get((py * w + px) * 4 + 3))
                    .is_some_and(|&a| a >= SOLID_ALPHA)
        })
    };
    let pressing = mouse.just_pressed(MouseButton::Left)
        || mouse.just_pressed(MouseButton::Right)
        || mouse.just_pressed(MouseButton::Middle);
    // If a mouse button is already held from a 3D world camera drag (!o.held),
    // the world keeps ownership of the pointer until the button is released.
    let world_drag = !o.held
        && !pressing
        && (mouse.pressed(MouseButton::Left)
            || mouse.pressed(MouseButton::Right)
            || mouse.pressed(MouseButton::Middle));
    let mut over = if world_drag { false } else { solid || o.held };
    // A press is decided by the lock-free Z-ordered hit-test rect list
    // published after each frame, falling back to `hits_stage()` when a
    // newly opened panel may not have published its bounds yet or when the
    // cached `cursor_over()` may be stale from the previous cursor position.
    if pressing && !o.held {
        let lx = flash_hud::PhysicalPx::new(x as f32).to_logical(o.scale_factor);
        let ly = flash_hud::PhysicalPx::new(y as f32).to_logical(o.scale_factor);
        if o.thread.hit_test_rects(lx, ly) {
            over = true;
        } else if o.panel_sync_due.is_some() || (using_shared_gpu && solid && cursor_moved) {
            over = o.thread.hits_stage();
        }
    } else if wheel.delta.y != 0.0 && !o.held && !world_drag && using_shared_gpu && solid && cursor_moved {
        let lx = flash_hud::PhysicalPx::new(x as f32).to_logical(o.scale_factor);
        let ly = flash_hud::PhysicalPx::new(y as f32).to_logical(o.scale_factor);
        if !o.thread.hit_test_rects(lx, ly) {
            over = o.thread.hits_stage();
        }
    }
    // A click in the world while the HUD listens for them: SWTOR's
    // `onGameClick` (an icon carried by the dragger is let go on nothing).
    if o.game_mouse_interest
        && !o.held
        && !over
        && (mouse.just_released(MouseButton::Left) || mouse.just_released(MouseButton::Right))
    {
        o.thread.invoke("onGameClick", vec![]);
    }
    for (button, right) in [(MouseButton::Left, false), (MouseButton::Right, true)] {
        if over && mouse.just_pressed(button) {
            o.thread.mouse(flash_hud::Mouse::Down { x, y, right });
            o.held = true;
            if !right {
                o.press_at = Some((x, y, std::time::Instant::now()));
            }
        }
        if o.held && mouse.just_released(button) {
            o.thread.mouse(flash_hud::Mouse::Up { x, y, right });
            // An item carried off the HUD and let go over the world is the
            // HUD's to answer (`endDrag(-1)`). When its drag state has gone
            // stale and it does not, the host asks about the item itself.
            if !right
                && let Some((px, py, pressed_at)) = o.press_at.take()
                && o.drag_source.is_some()
                && o.drag_begun_at.is_some_and(|t| t >= pressed_at)
                && !solid
                && (x - px).hypot(y - py) > 4.0
            {
                o.world_drop_due = Some(std::time::Instant::now() + std::time::Duration::from_millis(400));
            }
        }
    }
    if over && mouse.just_pressed(MouseButton::Middle) {
        o.thread.mouse(flash_hud::Mouse::MiddleDown { x, y });
        o.held = true;
    }
    if o.held && mouse.just_released(MouseButton::Middle) {
        o.thread.mouse(flash_hud::Mouse::MiddleUp { x, y });
    }
    if over && wheel.delta.y != 0.0 {
        o.thread
            .mouse(flash_hud::Mouse::Wheel(f64::from(wheel.delta.y)));
    }
    // The world gets the mouse back once every button is up.
    game.hud_pointer = over;
    if !mouse.pressed(MouseButton::Left)
        && !mouse.pressed(MouseButton::Right)
        && !mouse.pressed(MouseButton::Middle)
    {
        o.held = false;
    }
}

/// Reconciles shipped game window booleans with `WindowRegistry`'s ordered Escape stack.
pub(super) fn reconcile_shipped_windows(
    o: &mut Overlay,
    g: &crate::Game,
    taxi_open: bool,
    elevator_open: bool,
    vendor_open: bool,
    rewards_open: bool,
) {
    o.windows
        .reconcile_shipped_escape("__shipped:game_options", o.game_options_open);
    o.windows
        .reconcile_shipped_escape("__shipped:prefs", g.flash_prefs_open);
    o.windows
        .reconcile_shipped_escape("__shipped:char_sheet", o.char_sheet_open);
    o.windows
        .reconcile_shipped_escape("__shipped:inventory", o.inventory_open);
    o.windows
        .reconcile_shipped_escape("__shipped:abilities", o.abilities_open);
    o.windows
        .reconcile_shipped_escape("__shipped:mission_log", o.mission_log_open);
    o.windows
        .reconcile_shipped_escape("__shipped:map", o.map_open);
    o.windows
        .reconcile_shipped_escape("__shipped:galaxy_map", o.galaxy_map_open);
    o.windows
        .reconcile_shipped_escape("__shipped:ship", o.ship_open);
    o.windows
        .reconcile_shipped_escape("__shipped:crew_skills", o.crew_skills_open);
    o.windows
        .reconcile_shipped_escape("__shipped:layout", o.layout_editor_open);
    o.windows.reconcile_shipped_escape("__shipped:taxi", taxi_open);
    o.windows
        .reconcile_shipped_escape("__shipped:elevator", elevator_open);
    o.windows
        .reconcile_shipped_escape("__shipped:vendor", vendor_open);
    o.windows
        .reconcile_shipped_escape("__shipped:pending_rewards", rewards_open);
}

/// Notes whether any HUD window is open, so an open window frees the mouse
/// in the action camera. The preferences window has its own flag.
pub(super) fn window_open(
    mut overlay: ResMut<Overlay>,
    mut game: ResMut<crate::Game>,
    taxi: Option<Res<crate::taxi::TaxiWindow>>,
    elevator: Option<Res<crate::elevators::ElevatorWindow>>,
    vendor: Option<Res<super::vendor::VendorSession>>,
    rewards: Option<Res<super::mission_reward::PendingRewards>>,
) {
    let taxi_open = taxi.is_some();
    let elevator_open = elevator.is_some();
    let vendor_open = vendor.is_some_and(|v| v.open);
    let rewards_open = rewards.is_some_and(|r| r.window_open);
    {
        let o = &mut *overlay;
        let g = &*game;
        reconcile_shipped_windows(o, g, taxi_open, elevator_open, vendor_open, rewards_open);
    }
    let o = &*overlay;
    let open = o.windows.any_frees_cursor()
        || o.game_options_open
        || o.char_sheet_open
        || o.inventory_open
        || o.mission_log_open
        || o.death_window_open
        || o.abilities_open
        || o.map_open
        || o.galaxy_map_open
        || o.layout_editor_open
        || o.ship_open
        || o.crew_skills_open
        || o.loot_open
        || taxi_open
        || elevator_open
        || vendor_open
        || rewards_open;
    if game.flash_window_open != open {
        game.flash_window_open = open;
    }
}

/// SWTOR's Escape, in its order: it closes only the topmost open window on
/// the Escape stack (covering both shipped game windows and custom menus with
/// `close_on_escape: true`), then clears the target, and only with nothing
/// open or targeted opens the game options (Quit Game, Logout, Preferences, ...).
#[allow(clippy::too_many_arguments)]
pub(super) fn escape(
    mut overlay: ResMut<Overlay>,
    mut game: ResMut<crate::Game>,
    taxi: Option<Res<crate::taxi::TaxiWindow>>,
    elevator: Option<Res<crate::elevators::ElevatorWindow>>,
    mut vendor: Option<ResMut<super::vendor::VendorSession>>,
    mut pending_rewards: Option<ResMut<super::mission_reward::PendingRewards>>,
    mut save_menu: Option<ResMut<crate::save_menu::SaveMenuState>>,
    picker: Option<Res<viewer::chooser::Picker>>,
    enemy_list: Option<Res<crate::spawner::EnemyPicker>>,
) {
    if !std::mem::take(&mut game.escape) {
        return;
    }
    let _ = &mut save_menu;
    // Map picker and enemy spawner handle Escape themselves (clearing search
    // filter first, then closing the picker, which hides the Flash shell).
    if picker.is_some() || enemy_list.is_some() {
        return;
    }
    let o = &mut *overlay;
    // When a Flash TextInput/SearchBar or Bevy Wardrobe text box holds focus,
    // Escape blurs the field instead of closing the window.
    if o.wardrobe_typing || o.thread.text_focused() {
        return;
    }
    let g = &mut *game;
    let taxi_open = taxi.is_some();
    let elevator_open = elevator.is_some();
    let vendor_open = vendor.as_deref().is_some_and(|v| v.open);
    let rewards_open = pending_rewards.as_deref().is_some_and(|r| r.window_open);
    reconcile_shipped_windows(o, g, taxi_open, elevator_open, vendor_open, rewards_open);

    // A modal custom menu with `close_on_escape: false` blocks Escape fallthrough.
    if o.windows.has_blocking_modal() {
        return;
    }

    if let Some(top_id) = o.windows.pop_topmost_escape() {
        match top_id.as_str() {
            "__shipped:game_options" => {
                o.game_options_open = false;
                o.thread
                    .invoke("onChangedGameOptionsEnabled", vec![Value::Bool(false)]);
            }
            "__shipped:prefs" => {
                g.flash_prefs_open = false;
                o.prefs_open = false;
                o.thread
                    .invoke("onChangedPreferencesWindowEnabled", vec![Value::Bool(false)]);
            }
            "__shipped:char_sheet" => {
                o.char_sheet_open = false;
                o.thread
                    .invoke("onChangedCharacterSheetEnabled", vec![Value::Bool(false)]);
            }
            "__shipped:inventory" => {
                o.inventory_open = false;
                o.thread
                    .invoke("onChangedGuiInventoryEnabled", vec![Value::Bool(false)]);
            }
            "__shipped:abilities" => {
                o.abilities_open = false;
                o.thread
                    .invoke("onChangedAbilityPageEnabled", vec![Value::Bool(false)]);
            }
            "__shipped:mission_log" => {
                o.mission_log_open = false;
                o.thread
                    .invoke("onChangedMissionLogEnabled", vec![Value::Bool(false)]);
            }
            "__shipped:map" => {
                o.map_open = false;
                o.thread.invoke("showWorldMap", vec![Value::Bool(false)]);
            }
            // The movie decides: a planet's view goes back to the galaxy,
            // and the galaxy's asks the host to close the map.
            "__shipped:galaxy_map" => {
                o.thread.invoke_function("onHandleGUICancel", vec![]);
            }
            "__shipped:ship" => {
                o.ship_open = false;
                o.thread
                    .invoke("onChangedShipSheetEnabled", vec![Value::Bool(false)]);
            }
            "__shipped:crew_skills" => {
                o.crew_skills_open = false;
                o.thread
                    .invoke("onChangedGuiCrewSkillsEnabled", vec![Value::Bool(false)]);
            }
            "__shipped:layout" => {
                o.layout_editor_open = false;
                o.thread
                    .invoke("asInvokeOnToggleEditMode", vec![Value::Bool(false)]);
            }
            "__shipped:taxi" => {
                crate::taxi::close();
            }
            "__shipped:elevator" => {
                crate::elevators::shut_window(o);
            }
            "__shipped:vendor" => {
                if let Some(ref mut v) = vendor {
                    v.close(&o.thread);
                }
            }
            "__shipped:pending_rewards" => {
                if let Some(ref mut pr) = pending_rewards {
                    pr.dismiss(&o.thread);
                }
            }
            custom_or_registered => {
                let entry_info = o
                    .windows
                    .iter_entries()
                    .find(|w| w.id == custom_or_registered)
                    .map(|w| (w.is_custom, w.toggle_event.clone()));
                if let Some((is_custom, toggle_event)) = entry_info {
                    if is_custom {
                        o.thread.set_custom_menu_visible(custom_or_registered, false);
                    } else if let Some(ev) = toggle_event {
                        o.thread.invoke(&ev, vec![Value::Bool(false)]);
                    }
                }
            }
        }
        return;
    }

    let targeted = g.soft.current.is_some()
        || g.picked_npc.is_some()
        || g.world
            .unit(sim::demo::PLAYER)
            .is_some_and(|u| u.target.is_some());
    if targeted {
        g.soft.current = None;
        g.soft.locked = false;
        g.picked_npc = None;
        g.queued.push(play::Intent::SetTarget(None));
        return;
    }
    o.game_options_open = true;
    o.windows.push_escape("__shipped:game_options");
    o.thread
        .invoke("onChangedGameOptionsEnabled", vec![Value::Bool(true)]);
}

/// Forward keyboard, character (`CharEvent`), and clipboard (`Ctrl+V`/`C`/`X`/`A`)
/// input to the Scaleform HUD movie (`SF_GFx_GUIControl` key/char slots).
pub(super) fn forward_keyboard(
    overlay: Res<Overlay>,
    game: Res<crate::Game>,
    keys: Res<ButtonInput<KeyCode>>,
    mut events: MessageReader<bevy::input::keyboard::KeyboardInput>,
    picker: Option<Res<viewer::chooser::Picker>>,
    // The enemy spawner's list while it is open (`EnemyList`, every enemy
    // record, is there from an area's load on and took the keys for good).
    enemy_list: Option<Res<crate::spawner::EnemyPicker>>,
) {
    if !overlay.shown
        || overlay.wardrobe_typing
        || game.creating
        || game.menu.open
        || picker.is_some()
        || enemy_list.is_some()
    {
        events.clear();
        return;
    }
    let ctrl = keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight);
    for ev in events.read() {
        let pressed = ev.state == bevy::input::ButtonState::Pressed;
        if pressed && ctrl {
            match ev.key_code {
                KeyCode::KeyV => {
                    overlay.thread.key(flash_hud::KeyInput::Control(
                        flash_hud::TextControlCode::Paste,
                    ));
                    continue;
                }
                KeyCode::KeyC => {
                    overlay.thread.key(flash_hud::KeyInput::Control(
                        flash_hud::TextControlCode::Copy,
                    ));
                    continue;
                }
                KeyCode::KeyX => {
                    overlay.thread.key(flash_hud::KeyInput::Control(
                        flash_hud::TextControlCode::Cut,
                    ));
                    continue;
                }
                KeyCode::KeyA => {
                    overlay.thread.key(flash_hud::KeyInput::Control(
                        flash_hud::TextControlCode::SelectAll,
                    ));
                    continue;
                }
                _ => {}
            }
        }
        if pressed && overlay.typing() {
            match ev.key_code {
                KeyCode::Backspace => {
                    overlay.thread.key(flash_hud::KeyInput::Control(
                        flash_hud::TextControlCode::Backspace,
                    ));
                }
                KeyCode::Delete => {
                    overlay.thread.key(flash_hud::KeyInput::Control(
                        flash_hud::TextControlCode::Delete,
                    ));
                }
                KeyCode::ArrowLeft => {
                    overlay.thread.key(flash_hud::KeyInput::Control(
                        flash_hud::TextControlCode::MoveLeft,
                    ));
                }
                KeyCode::ArrowRight => {
                    overlay.thread.key(flash_hud::KeyInput::Control(
                        flash_hud::TextControlCode::MoveRight,
                    ));
                }
                KeyCode::Home => {
                    overlay.thread.key(flash_hud::KeyInput::Control(
                        flash_hud::TextControlCode::MoveLeftLine,
                    ));
                }
                KeyCode::End => {
                    overlay.thread.key(flash_hud::KeyInput::Control(
                        flash_hud::TextControlCode::MoveRightLine,
                    ));
                }
                _ => {}
            }
            if !ctrl && let Some(ref text) = ev.text {
                for ch in text.chars() {
                    if !ch.is_control() {
                        overlay.thread.key(flash_hud::KeyInput::Text(ch));
                    }
                }
            }
        }
        let focus_active = overlay.typing()
            || game.flash_prefs_open
            || overlay.windows.any_custom_open_or_focused();
        let desc = bevy_key_to_ruffle(ev.key_code).filter(|_| {
            focus_active
                || matches!(
                    ev.key_code,
                    KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Escape | KeyCode::Tab
                )
        });
        if let Some(d) = desc {
            overlay.thread.key(if pressed {
                flash_hud::KeyInput::Down(d)
            } else {
                flash_hud::KeyInput::Up(d)
            });
        }
    }
}

/// Map a Bevy `KeyCode` to a Ruffle `KeyDescriptor`.
fn bevy_key_to_ruffle(key: KeyCode) -> Option<flash_hud::KeyDescriptor> {
    use flash_hud::{KeyDescriptor, KeyLocation, LogicalKey, NamedKey, PhysicalKey};

    let kd = |physical_key, logical_key, key_location| KeyDescriptor {
        physical_key,
        logical_key,
        key_location,
    };
    let named = |physical_key, name, key_location| {
        kd(physical_key, LogicalKey::Named(name), key_location)
    };
    let ch = |physical_key, c, key_location| {
        kd(physical_key, LogicalKey::Character(c), key_location)
    };

    Some(match key {
        KeyCode::Enter => named(PhysicalKey::Enter, NamedKey::Enter, KeyLocation::Standard),
        KeyCode::NumpadEnter => named(PhysicalKey::NumpadEnter, NamedKey::Enter, KeyLocation::Numpad),
        KeyCode::Escape => named(PhysicalKey::Escape, NamedKey::Escape, KeyLocation::Standard),
        KeyCode::Tab => named(PhysicalKey::Tab, NamedKey::Tab, KeyLocation::Standard),
        KeyCode::Backspace => named(PhysicalKey::Backspace, NamedKey::Backspace, KeyLocation::Standard),
        KeyCode::Delete => named(PhysicalKey::Delete, NamedKey::Delete, KeyLocation::Standard),
        KeyCode::Insert => named(PhysicalKey::Insert, NamedKey::Insert, KeyLocation::Standard),
        KeyCode::Home => named(PhysicalKey::Home, NamedKey::Home, KeyLocation::Standard),
        KeyCode::End => named(PhysicalKey::End, NamedKey::End, KeyLocation::Standard),
        KeyCode::PageUp => named(PhysicalKey::PageUp, NamedKey::PageUp, KeyLocation::Standard),
        KeyCode::PageDown => named(PhysicalKey::PageDown, NamedKey::PageDown, KeyLocation::Standard),
        KeyCode::ArrowUp => named(PhysicalKey::ArrowUp, NamedKey::ArrowUp, KeyLocation::Standard),
        KeyCode::ArrowDown => named(PhysicalKey::ArrowDown, NamedKey::ArrowDown, KeyLocation::Standard),
        KeyCode::ArrowLeft => named(PhysicalKey::ArrowLeft, NamedKey::ArrowLeft, KeyLocation::Standard),
        KeyCode::ArrowRight => named(PhysicalKey::ArrowRight, NamedKey::ArrowRight, KeyLocation::Standard),
        KeyCode::Space => ch(PhysicalKey::Space, ' ', KeyLocation::Standard),

        KeyCode::ShiftLeft => named(PhysicalKey::ShiftLeft, NamedKey::Shift, KeyLocation::Left),
        KeyCode::ShiftRight => named(PhysicalKey::ShiftRight, NamedKey::Shift, KeyLocation::Right),
        KeyCode::ControlLeft => named(PhysicalKey::ControlLeft, NamedKey::Control, KeyLocation::Left),
        KeyCode::ControlRight => named(PhysicalKey::ControlRight, NamedKey::Control, KeyLocation::Right),
        KeyCode::AltLeft => named(PhysicalKey::AltLeft, NamedKey::Alt, KeyLocation::Left),
        KeyCode::AltRight => named(PhysicalKey::AltRight, NamedKey::Alt, KeyLocation::Right),
        KeyCode::SuperLeft => named(PhysicalKey::SuperLeft, NamedKey::Super, KeyLocation::Left),
        KeyCode::SuperRight => named(PhysicalKey::SuperRight, NamedKey::Super, KeyLocation::Right),
        KeyCode::CapsLock => named(PhysicalKey::CapsLock, NamedKey::CapsLock, KeyLocation::Standard),
        KeyCode::NumLock => named(PhysicalKey::NumLock, NamedKey::NumLock, KeyLocation::Numpad),
        KeyCode::ScrollLock => named(PhysicalKey::ScrollLock, NamedKey::ScrollLock, KeyLocation::Standard),
        KeyCode::PrintScreen => named(PhysicalKey::PrintScreen, NamedKey::PrintScreen, KeyLocation::Standard),
        KeyCode::Pause => named(PhysicalKey::Pause, NamedKey::Pause, KeyLocation::Standard),
        KeyCode::ContextMenu => named(PhysicalKey::ContextMenu, NamedKey::ContextMenu, KeyLocation::Standard),

        KeyCode::F1 => named(PhysicalKey::F1, NamedKey::F1, KeyLocation::Standard),
        KeyCode::F2 => named(PhysicalKey::F2, NamedKey::F2, KeyLocation::Standard),
        KeyCode::F3 => named(PhysicalKey::F3, NamedKey::F3, KeyLocation::Standard),
        KeyCode::F4 => named(PhysicalKey::F4, NamedKey::F4, KeyLocation::Standard),
        KeyCode::F5 => named(PhysicalKey::F5, NamedKey::F5, KeyLocation::Standard),
        KeyCode::F6 => named(PhysicalKey::F6, NamedKey::F6, KeyLocation::Standard),
        KeyCode::F7 => named(PhysicalKey::F7, NamedKey::F7, KeyLocation::Standard),
        KeyCode::F8 => named(PhysicalKey::F8, NamedKey::F8, KeyLocation::Standard),
        KeyCode::F9 => named(PhysicalKey::F9, NamedKey::F9, KeyLocation::Standard),
        KeyCode::F10 => named(PhysicalKey::F10, NamedKey::F10, KeyLocation::Standard),
        KeyCode::F11 => named(PhysicalKey::F11, NamedKey::F11, KeyLocation::Standard),
        KeyCode::F12 => named(PhysicalKey::F12, NamedKey::F12, KeyLocation::Standard),

        KeyCode::KeyA => ch(PhysicalKey::KeyA, 'a', KeyLocation::Standard),
        KeyCode::KeyB => ch(PhysicalKey::KeyB, 'b', KeyLocation::Standard),
        KeyCode::KeyC => ch(PhysicalKey::KeyC, 'c', KeyLocation::Standard),
        KeyCode::KeyD => ch(PhysicalKey::KeyD, 'd', KeyLocation::Standard),
        KeyCode::KeyE => ch(PhysicalKey::KeyE, 'e', KeyLocation::Standard),
        KeyCode::KeyF => ch(PhysicalKey::KeyF, 'f', KeyLocation::Standard),
        KeyCode::KeyG => ch(PhysicalKey::KeyG, 'g', KeyLocation::Standard),
        KeyCode::KeyH => ch(PhysicalKey::KeyH, 'h', KeyLocation::Standard),
        KeyCode::KeyI => ch(PhysicalKey::KeyI, 'i', KeyLocation::Standard),
        KeyCode::KeyJ => ch(PhysicalKey::KeyJ, 'j', KeyLocation::Standard),
        KeyCode::KeyK => ch(PhysicalKey::KeyK, 'k', KeyLocation::Standard),
        KeyCode::KeyL => ch(PhysicalKey::KeyL, 'l', KeyLocation::Standard),
        KeyCode::KeyM => ch(PhysicalKey::KeyM, 'm', KeyLocation::Standard),
        KeyCode::KeyN => ch(PhysicalKey::KeyN, 'n', KeyLocation::Standard),
        KeyCode::KeyO => ch(PhysicalKey::KeyO, 'o', KeyLocation::Standard),
        KeyCode::KeyP => ch(PhysicalKey::KeyP, 'p', KeyLocation::Standard),
        KeyCode::KeyQ => ch(PhysicalKey::KeyQ, 'q', KeyLocation::Standard),
        KeyCode::KeyR => ch(PhysicalKey::KeyR, 'r', KeyLocation::Standard),
        KeyCode::KeyS => ch(PhysicalKey::KeyS, 's', KeyLocation::Standard),
        KeyCode::KeyT => ch(PhysicalKey::KeyT, 't', KeyLocation::Standard),
        KeyCode::KeyU => ch(PhysicalKey::KeyU, 'u', KeyLocation::Standard),
        KeyCode::KeyV => ch(PhysicalKey::KeyV, 'v', KeyLocation::Standard),
        KeyCode::KeyW => ch(PhysicalKey::KeyW, 'w', KeyLocation::Standard),
        KeyCode::KeyX => ch(PhysicalKey::KeyX, 'x', KeyLocation::Standard),
        KeyCode::KeyY => ch(PhysicalKey::KeyY, 'y', KeyLocation::Standard),
        KeyCode::KeyZ => ch(PhysicalKey::KeyZ, 'z', KeyLocation::Standard),

        KeyCode::Digit0 => ch(PhysicalKey::Digit0, '0', KeyLocation::Standard),
        KeyCode::Digit1 => ch(PhysicalKey::Digit1, '1', KeyLocation::Standard),
        KeyCode::Digit2 => ch(PhysicalKey::Digit2, '2', KeyLocation::Standard),
        KeyCode::Digit3 => ch(PhysicalKey::Digit3, '3', KeyLocation::Standard),
        KeyCode::Digit4 => ch(PhysicalKey::Digit4, '4', KeyLocation::Standard),
        KeyCode::Digit5 => ch(PhysicalKey::Digit5, '5', KeyLocation::Standard),
        KeyCode::Digit6 => ch(PhysicalKey::Digit6, '6', KeyLocation::Standard),
        KeyCode::Digit7 => ch(PhysicalKey::Digit7, '7', KeyLocation::Standard),
        KeyCode::Digit8 => ch(PhysicalKey::Digit8, '8', KeyLocation::Standard),
        KeyCode::Digit9 => ch(PhysicalKey::Digit9, '9', KeyLocation::Standard),

        KeyCode::Numpad0 => ch(PhysicalKey::Numpad0, '0', KeyLocation::Numpad),
        KeyCode::Numpad1 => ch(PhysicalKey::Numpad1, '1', KeyLocation::Numpad),
        KeyCode::Numpad2 => ch(PhysicalKey::Numpad2, '2', KeyLocation::Numpad),
        KeyCode::Numpad3 => ch(PhysicalKey::Numpad3, '3', KeyLocation::Numpad),
        KeyCode::Numpad4 => ch(PhysicalKey::Numpad4, '4', KeyLocation::Numpad),
        KeyCode::Numpad5 => ch(PhysicalKey::Numpad5, '5', KeyLocation::Numpad),
        KeyCode::Numpad6 => ch(PhysicalKey::Numpad6, '6', KeyLocation::Numpad),
        KeyCode::Numpad7 => ch(PhysicalKey::Numpad7, '7', KeyLocation::Numpad),
        KeyCode::Numpad8 => ch(PhysicalKey::Numpad8, '8', KeyLocation::Numpad),
        KeyCode::Numpad9 => ch(PhysicalKey::Numpad9, '9', KeyLocation::Numpad),
        KeyCode::NumpadAdd => ch(PhysicalKey::NumpadAdd, '+', KeyLocation::Numpad),
        KeyCode::NumpadSubtract => ch(PhysicalKey::NumpadSubtract, '-', KeyLocation::Numpad),
        KeyCode::NumpadMultiply => ch(PhysicalKey::NumpadMultiply, '*', KeyLocation::Numpad),
        KeyCode::NumpadDivide => ch(PhysicalKey::NumpadDivide, '/', KeyLocation::Numpad),
        KeyCode::NumpadDecimal => ch(PhysicalKey::NumpadDecimal, '.', KeyLocation::Numpad),
        KeyCode::NumpadComma => ch(PhysicalKey::NumpadComma, ',', KeyLocation::Numpad),

        KeyCode::Backquote => ch(PhysicalKey::Backquote, '`', KeyLocation::Standard),
        KeyCode::Minus => ch(PhysicalKey::Minus, '-', KeyLocation::Standard),
        KeyCode::Equal => ch(PhysicalKey::Equal, '=', KeyLocation::Standard),
        KeyCode::BracketLeft => ch(PhysicalKey::BracketLeft, '[', KeyLocation::Standard),
        KeyCode::BracketRight => ch(PhysicalKey::BracketRight, ']', KeyLocation::Standard),
        KeyCode::Backslash => ch(PhysicalKey::Backslash, '\\', KeyLocation::Standard),
        KeyCode::Semicolon => ch(PhysicalKey::Semicolon, ';', KeyLocation::Standard),
        KeyCode::Quote => ch(PhysicalKey::Quote, '\'', KeyLocation::Standard),
        KeyCode::Comma => ch(PhysicalKey::Comma, ',', KeyLocation::Standard),
        KeyCode::Period => ch(PhysicalKey::Period, '.', KeyLocation::Standard),
        KeyCode::Slash => ch(PhysicalKey::Slash, '/', KeyLocation::Standard),

        _ => return None,
    })
}
