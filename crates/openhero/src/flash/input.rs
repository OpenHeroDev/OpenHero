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
    Overlay, SavedProfiles, bevy_char_sheet, commands as hud_commands, flytext_ui, inventory_ui,
    menubar_ui,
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
    save_menu: Option<Res<crate::save_menu::SaveMenuState>>,
) {
    let opts_hash =
        options_fingerprint(&game, overlay.bevy_char_sheet_enabled, &cmd_ctx.display);
    if overlay.last_options_hash != Some(opts_hash) {
        overlay.last_options_hash = Some(opts_hash);
        let window_size = windows
            .iter()
            .next()
            .map(|(w, _)| UVec2::new(w.physical_width(), w.physical_height()));
        let opts = build_options(
            &game,
            overlay.bevy_char_sheet_enabled,
            &cmd_ctx.display,
            window_size,
        );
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
        && !overlay.typing();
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
    let in_menubar_dock = dock.open
        && dock.menubar_page_active
        && dock.rect.is_some_and(|[x0, y0, x1, y1]| {
            x >= f64::from(x0) && x <= f64::from(x1) && y >= f64::from(y0) && y <= f64::from(y1)
        });
    let in_issue_dock = dock.open
        && dock.testing_page_active
        && dock.rect.is_some_and(|rect| {
            let [x0, y0, x1, y1] = menubar_ui::issue_button_rect(rect, o.size);
            x >= f64::from(x0) && x <= f64::from(x1) && y >= f64::from(y0) && y <= f64::from(y1)
        });
    let in_bevy_char_sheet = o.bevy_char_sheet_enabled
        && dock.char_sheet_open
        && dock.char_sheet_rect.is_some_and(|rect| {
            let [x0, y0, x1, y1] = bevy_char_sheet::inset_char_sheet_rect(rect);
            x >= f64::from(x0) && x <= f64::from(x1) && y >= f64::from(y0) && y <= f64::from(y1)
        });
    let in_wardrobe = o.wardrobe_open
        && super::wardrobe_ui::covers(
            (x / f64::from(o.size.0.max(1))) as f32,
            (y / f64::from(o.size.1.max(1))) as f32,
        );
    let in_save_menu = save_menu.as_deref().is_some_and(|s| {
        let nx = x as f32 / o.size.0.max(1) as f32;
        let ny = y as f32 / o.size.1.max(1) as f32;
        s.pointer_over(nx, ny)
    });
    let in_dock =
        in_menubar_dock || in_issue_dock || in_bevy_char_sheet || in_wardrobe || in_save_menu;
    if in_dock && !o.held {
        if o.cursor.take().is_some() {
            o.thread.mouse(flash_hud::Mouse::Leave);
        }
        game.hud_pointer = true;
        return;
    }
    if o.cursor != Some((x, y)) {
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
    let mut over = solid || o.held;
    // A press is decided by the movie's own pick, asked at the moment of the
    // press. The cached answer is one frame old, and that frame is the one a
    // window opened on, so a click just after an open used to fall through
    // to the world.
    let pressing = mouse.just_pressed(MouseButton::Left)
        || mouse.just_pressed(MouseButton::Right)
        || mouse.just_pressed(MouseButton::Middle);
    if pressing && !o.held {
        over = o.thread.hits_stage();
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
    if o.world_drop_due.is_some_and(|t| std::time::Instant::now() >= t) {
        o.world_drop_due = None;
        // Still carrying: nobody answered the drop.
        if let Some((src, src_target)) = o.drag_source.take() {
            super::destroy::request(src_target, src, &inventory);
            o.thread.invoke("setDragger", vec![Value::Null]);
            o.thread.invoke("onGameClick", vec![]);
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

/// Notes whether any HUD window is open, so an open window frees the mouse
/// in the action camera. The preferences window has its own flag.
pub(super) fn window_open(
    overlay: Res<Overlay>,
    mut game: ResMut<crate::Game>,
    taxi: Option<Res<crate::taxi::TaxiWindow>>,
    elevator: Option<Res<crate::elevators::ElevatorWindow>>,
    vendor: Option<Res<super::vendor::VendorSession>>,
    rewards: Option<Res<super::mission_reward::PendingRewards>>,
) {
    let o = &*overlay;
    let open = o.game_options_open
        || o.char_sheet_open
        || o.inventory_open
        || o.mission_log_open
        || o.death_window_open
        || o.abilities_open
        || o.map_open
        || o.layout_editor_open
        || o.ship_open
        || o.crew_skills_open
        || o.loot_open
        || o.wardrobe_open
        || taxi.is_some()
        || elevator.is_some()
        || vendor.is_some_and(|v| v.open)
        || rewards.is_some_and(|r| r.window_open);
    if game.flash_window_open != open {
        game.flash_window_open = open;
    }
}

/// SWTOR's Escape, in its order: it closes the open windows first, then
/// clears the target, and only with nothing open or targeted opens the game
/// options (Quit Game, Logout, Preferences, ...). The world map's overlay
/// stays up, as in SWTOR.
pub(super) fn escape(
    mut overlay: ResMut<Overlay>,
    mut game: ResMut<crate::Game>,
    taxi: Option<Res<crate::taxi::TaxiWindow>>,
    elevator: Option<Res<crate::elevators::ElevatorWindow>>,
    mut vendor: Option<ResMut<super::vendor::VendorSession>>,
    mut pending_rewards: Option<ResMut<super::mission_reward::PendingRewards>>,
    mut save_menu: Option<ResMut<crate::save_menu::SaveMenuState>>,
) {
    if !std::mem::take(&mut game.escape) {
        return;
    }
    if save_menu
        .as_deref_mut()
        .is_some_and(|s| s.close_modal())
    {
        return;
    }
    let o = &mut *overlay;
    let g = &mut *game;
    let mut closed = false;
    let mut shut = |open: &mut bool, invoke: &str| {
        if std::mem::take(open) {
            o.thread.invoke(invoke, vec![Value::Bool(false)]);
            closed = true;
        }
    };
    shut(&mut o.game_options_open, "onChangedGameOptionsEnabled");
    shut(&mut g.flash_prefs_open, "onChangedPreferencesWindowEnabled");
    shut(&mut o.char_sheet_open, "onChangedCharacterSheetEnabled");
    shut(&mut o.inventory_open, "onChangedGuiInventoryEnabled");
    shut(&mut o.abilities_open, "onChangedAbilityPageEnabled");
    shut(&mut o.mission_log_open, "onChangedMissionLogEnabled");
    shut(&mut o.map_open, "showWorldMap");
    shut(&mut o.ship_open, "onChangedShipSheetEnabled");
    shut(&mut o.crew_skills_open, "onChangedGuiCrewSkillsEnabled");
    shut(&mut o.layout_editor_open, "asInvokeOnToggleEditMode");
    // The wardrobe puts itself away once it sees this.
    closed |= std::mem::take(&mut o.wardrobe_open);
    o.prefs_open = g.flash_prefs_open;
    if taxi.is_some() {
        crate::taxi::close();
        closed = true;
    }
    if elevator.is_some() {
        crate::elevators::shut_window(o);
        closed = true;
    }
    if let Some(ref mut v) = vendor
        && v.open
    {
        v.close(&o.thread);
        closed = true;
    }
    if let Some(ref mut pr) = pending_rewards
        && pr.window_open
    {
        pr.dismiss(&o.thread);
        closed = true;
    }
    if closed {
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
        if pressed {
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
        let desc = match ev.key_code {
            KeyCode::Enter | KeyCode::NumpadEnter => Some(flash_hud::KeyDescriptor {
                physical_key: flash_hud::PhysicalKey::Enter,
                logical_key: flash_hud::LogicalKey::Named(flash_hud::NamedKey::Enter),
                key_location: flash_hud::KeyLocation::Standard,
            }),
            KeyCode::Escape => Some(flash_hud::KeyDescriptor {
                physical_key: flash_hud::PhysicalKey::Escape,
                logical_key: flash_hud::LogicalKey::Named(flash_hud::NamedKey::Escape),
                key_location: flash_hud::KeyLocation::Standard,
            }),
            KeyCode::Tab => Some(flash_hud::KeyDescriptor {
                physical_key: flash_hud::PhysicalKey::Tab,
                logical_key: flash_hud::LogicalKey::Named(flash_hud::NamedKey::Tab),
                key_location: flash_hud::KeyLocation::Standard,
            }),
            _ => None,
        };
        if let Some(d) = desc {
            overlay.thread.key(if pressed {
                flash_hud::KeyInput::Down(d)
            } else {
                flash_hud::KeyInput::Up(d)
            });
        }
    }
}
