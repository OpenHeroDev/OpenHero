//! Player input, menu/picker actions, target picking, missions, combat step, and sync.

use super::*;
use crate::own_eyes::OwnEyes;
use crate::spawn_ledger::{Fall, SpawnLedger};
use bevy::tasks::{Task, block_on};
use play::CoverOrder;
use play::repeat::Asked;
use std::sync::Arc;
use swtor_story::item_catalog::ItemCatalog;
use swtor_story::placeables::rules::object_state;
use viewer::options::CombatStyle;
use viewer::wheel_places::WheelSlot;
use viewer_area::area_stream::object_use;
use viewer_area::hydra_runner::owners;
use viewer_bodies::own_body::{self, OwnBody, OwnSeat};

// Bevy system parameters are resources, not one argument list.
#[allow(clippy::too_many_arguments)]
pub fn read_input(
    mut game: ResMut<Game>,
    picker: Option<Res<viewer::chooser::Picker>>,
    mut commands: Commands,
    mut players: Option<ResMut<TestPlayers>>,
    mut builder: Option<ResMut<TestBodyBuilder>>,
    area: Option<Res<AreaMaterials>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    bodies: Query<(Entity, &Body)>,
    mut exit: MessageWriter<AppExit>,
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    (motion, scroll): (
        Res<AccumulatedMouseMotion>,
        Res<bevy::input::mouse::AccumulatedMouseScroll>,
    ),
    (pads, mut gate, time, real): (
        Query<(Entity, &Gamepad)>,
        ResMut<openhero_state::MenuPadGate>,
        Res<Time>,
        Res<Time<Real>>,
    ),
    (flash_input, windows, mut cover_hold): (
        Option<Res<openhero_state::FlashInputState>>,
        Query<&Window, With<PrimaryWindow>>,
        Local<CoverHold>,
    ),
) {
    let g = &mut *game;
    // A tactical pause stops the game's clock, but not the camera.
    let dt = if g.tactical.paused {
        real.delta_secs().min(0.25)
    } else {
        time.delta_secs()
    };
    // This comes before every early return below. The style is changed in the
    // Preferences window, and the camera has to move while it is still open.
    ease_shoulder(g, dt);
    // Keep the ability queue window synced to the options menu (`gameplay.txt`).
    g.queue
        .set_window(u64::from(g.menu.gameplay.ability_queue_ms.min(1000)));
    // The mouse wheel zooms the camera, as in SWTOR, unless the cursor is
    // over the HUD (which scrolls its own lists and the minimap's zoom) or
    // the character creator is open.
    // With the ability wheel open it turns that instead.
    let notches = match scroll.unit {
        bevy::input::mouse::MouseScrollUnit::Line => scroll.delta.y,
        bevy::input::mouse::MouseScrollUnit::Pixel => scroll.delta.y / 100.0,
    };
    if g.ability_wheel.open {
        // Scrolling down goes to the next entry.
        g.ability_wheel.scroll(-notches.round() as i32);
    } else if notches != 0.0
        && !g.creating
        && !g.hud_pointer
        && !g.menu.open
        && !g.menu.gameplay.first_person
        && g.talk.is_none()
    {
        let tuned = viewer::tune::Movement::current();
        let step = (1.0 + tuned.camera_zoom_step.max(0.0)).powf(-notches);
        g.zoom_target = (g.zoom_target * step).clamp(
            tuned.camera_zoom_min.max(0.0),
            tuned.camera_zoom_max.max(tuned.camera_zoom_min),
        );
    }
    // Character select shows the character but does not play it: no keys
    // walk or steer it, as with the HUD's preferences window open.
    // A HUD text field with the focus (a search box, a rename box, chat)
    // takes every key: none of them is a keybind until Enter/Escape end it.
    let (typing, charselect_active) = flash_input
        .as_deref()
        .map_or((false, false), |f| (f.typing, f.charselect_active));
    let held_back = g.flash_prefs_open || charselect_active || typing;
    // A scene whose conversation has yet to open, because the screen fades
    // first, is left the same way as a conversation.
    let leaves_scene = g.scene.open().is_some() && keys.just_pressed(KeyCode::Escape);
    // The gate hears about the gamepad in every frame, also in one that
    // returns early below. A button that is down when such a screen closes
    // means nothing to the game until it was let go.
    let game_reads = !(g.creating
        || g.menu.open
        || picker.is_some()
        || held_back
        || g.talk.is_some()
        || leaves_scene);
    let pad = gate.read(&pads, game_reads);
    if pad.lost {
        lose_pad(g);
        if !game_reads && !held_back {
            // The frame ends early, so what was let go is passed on now.
            let released = g.mapper.finish(0.0).released;
            act(
                g,
                &Frame {
                    released,
                    ..default()
                },
            );
        }
    }
    if g.creating {
        // The creator reads its own keys ([`creator::update`]).
        return;
    }
    if g.menu.open {
        menu_input(
            g,
            &keys,
            &mouse,
            &pad,
            &mut commands,
            players.as_deref_mut(),
            builder.as_deref_mut(),
            area.as_deref(),
            &bodies,
            &mut meshes,
            &mut materials,
            &mut images,
            &mut exit,
        );
        return;
    }
    if picker.is_some() {
        // While the area list is up, its keys are typing, not play: a filter
        // that reads "carrick" must not also walk the arena's placeholder.
        return;
    }
    if held_back {
        g.ability_wheel.cancel();
        let_go(g);
        g.mapper.release_all();
        let released = g.mapper.finish(0.0);
        // Escape closes the preferences window, as SWTOR's does, and so does
        // the gamepad's menu button. Both work on character select too. While
        // the player binds a key or a button, `typing` is on and the press goes
        // to the binding. While a menu has the gamepad, `pad.screen` is empty
        // and `menu_focus` closes the window.
        if g.flash_prefs_open && !typing {
            g.escape |= keys.just_pressed(KeyCode::Escape)
                || released.pressed.contains(&Action::Menu)
                || pad
                    .screen
                    .iter()
                    .any(|b| opens_menu(&g.mapper.profiles, *b));
        }
        act(
            g,
            &Frame {
                released: released.released,
                ..default()
            },
        );
        g.movement = (0.0, 0.0);
        g.frame.stick_pace = None;
        g.steer_keys = play::steer::Keys::default();
        g.mouse_steer = false;
        g.autorun = false;
        g.orbit = false;
        return;
    }
    if let Some(t) = &mut g.talk {
        let closed = talk_input(t, &keys, &pad.screen);
        // A conversation that has reached its end closes on its own, as
        // Escape would, and hands the camera and keys back to the player.
        // Played to its end it counts as spoken to (the "speak to" task);
        // left part way, it doesn't.
        let ended = t.walk.ended();
        if closed || ended {
            g.close_talk(!ended);
        }
        return;
    }
    if leaves_scene {
        g.close_talk(true);
        return;
    }
    for k in keys.get_just_pressed() {
        g.mapper.press(Source::Key(key_name(*k)));
        double_tap(g, *k, real.elapsed().as_millis() as u64);
    }
    for k in keys.get_just_released() {
        g.mapper.release(Source::Key(key_name(*k)));
    }
    // A key that came up while a conversation or a list had the keyboard.
    let pressed: Vec<String> = keys.get_pressed().map(|k| key_name(*k)).collect();
    g.mapper
        .release_missed_keys(|name| pressed.iter().any(|k| k == name));
    for (b, i) in [
        (MouseButton::Left, 0),
        (MouseButton::Right, 1),
        (MouseButton::Middle, 2),
    ] {
        // In the open ability wheel the middle button opens the edit mode.
        if b == MouseButton::Middle && mouse.just_pressed(b) && g.ability_wheel.open {
            ask_to_edit_wheel(g);
            continue;
        }
        // A click on the SWTOR HUD is the HUD's, not an attack or a turn.
        if mouse.just_pressed(b) && !g.hud_pointer && !click_is_taken(g, b) {
            g.mapper.press(Source::Mouse(i));
        }
        if mouse.just_released(b) {
            g.mapper.release(Source::Mouse(i));
        }
    }
    if motion.delta != Vec2::ZERO {
        g.mapper.mouse_motion(motion.delta.x, motion.delta.y);
    }
    // The gate has already taken out what belongs to a menu.
    for (button, down) in &pad.changes {
        // In the open ability wheel a click of the right stick opens the edit
        // mode, and does nothing else.
        if *down && *button == input::PadButton::RightStick && g.ability_wheel.open {
            ask_to_edit_wheel(g);
            continue;
        }
        if *down {
            g.mapper.press(Source::Pad(*button));
        } else {
            g.mapper.release(Source::Pad(*button));
        }
    }
    // In the ability wheel's edit mode both sticks choose a place, so the
    // character stands still.
    let walk = if g.wheel_places.editing {
        Vec2::ZERO
    } else {
        pad.left_stick
    };
    for (axis, travel) in [
        (PadAxis::LeftX, walk.x),
        (PadAxis::LeftY, walk.y),
        (PadAxis::RightX, pad.right_stick.x),
        // Stick up looks up; the rig's pitch takes "down" as positive, as the mouse gives it.
        (PadAxis::RightY, -pad.right_stick.y),
        (PadAxis::LeftTrigger, pad.triggers[0]),
        (PadAxis::RightTrigger, pad.triggers[1]),
    ] {
        g.mapper.axis(axis, travel);
    }
    if pad.menu_used {
        g.mapper.saw_gamepad();
    }
    // The menu button's hold goes by the real clock. The ability wheel can
    // slow the game's, and a tactical pause stops it.
    g.mapper
        .pass_hold_time(real.delta_secs(), g.menu.gameplay.gamepad_menus.hold_time);
    let axis =
        |a: KeyCode, b: KeyCode| keys.pressed(b) as i32 as f32 - keys.pressed(a) as i32 as f32;
    // The strafe and turn keys are bindings. The action style's defaults have
    // no strafe key, because Q blocks there and E groups the abilities.
    let side = |left: Action, right: Action| {
        g.mapper.is_held(right) as i32 as f32 - g.mapper.is_held(left) as i32 as f32
    };
    let turn = side(Action::TurnLeft, Action::TurnRight);
    let strafe = side(Action::StrafeLeft, Action::StrafeRight);
    // In the classic camera the keys steer the way SWTOR's do (`play::steer`):
    // W and S move along the facing, the turn keys turn, and the strafe keys
    // strafe.
    if g.rig.mode == Mode::Classic {
        g.steer_keys = play::steer::Keys {
            forward: axis(KeyCode::KeyS, KeyCode::KeyW),
            turn,
            strafe,
        };
        // Pressing W or S cancels autorun (matching SWTOR).
        if g.steer_keys.forward != 0.0 {
            g.autorun = false;
        }
        // `OPENHERO_SHOT_KEYS="<forward> <turn> <strafe>"` holds the keys for
        // a test run without a keyboard, such as "-1 0 0" for a backpedal.
        static SHOT_KEYS: std::sync::OnceLock<Option<play::steer::Keys>> =
            std::sync::OnceLock::new();
        if let Some(held) = *SHOT_KEYS.get_or_init(|| {
            let text = std::env::var("OPENHERO_SHOT_KEYS").ok()?;
            let v: Vec<f32> = text
                .split_whitespace()
                .filter_map(|n| n.parse().ok())
                .collect();
            if let [forward, turn, strafe] = v[..] {
                Some(play::steer::Keys {
                    forward,
                    turn,
                    strafe,
                })
            } else {
                None
            }
        }) {
            g.steer_keys = held;
        }
        // A test script's `steer:` step holds them the same way, until the next.
        if let Ok(held) = SCRIPT_STEER.lock()
            && let Some(held) = *held
        {
            g.steer_keys = held;
        }
        g.mapper.key_movement(0.0, 0.0);
    } else {
        g.steer_keys = play::steer::Keys::default();
        // The action camera turns the character with the view, so the turn keys
        // move it sideways as the strafe keys do.
        g.mapper.key_movement(
            (turn + strafe).clamp(-1.0, 1.0),
            axis(KeyCode::KeyS, KeyCode::KeyW),
        );
    }
    // SWTOR's mouse in the classic camera: the right button turns the
    // camera and the character with it (the turn keys strafe), the left
    // button turns only the camera, and both together run forward. A press
    // that began on the HUD stays the HUD's.
    // The ability wheel holds the camera still.
    let held = |b: MouseButton| mouse.pressed(b) && !g.hud_pointer && !g.wheel_is_up();
    let (left, right) = (held(MouseButton::Left), held(MouseButton::Right));
    g.mouse_steer = right;
    if g.rig.mode == Mode::Classic {
        g.orbit = left || right;
        g.mouse_run = left && right;
    } else {
        g.orbit = right;
        g.mouse_run = false;
    }
    let mut frame = g.mapper.finish(dt);
    if g.ability_wheel.open {
        let height = windows.single().map_or(1_080.0, |w| w.height().max(1.0));
        let wheel = &mut g.ability_wheel;
        wheel.point(motion.delta.x / height, motion.delta.y / height);
        wheel.stick(frame.right_stick.0, frame.right_stick.1);
        // The wheel can slow the game's clock, so it goes by the real one.
        wheel.tick(real.delta_secs());
    }
    act(g, &frame);
    // A slot clicked on the SWTOR HUD fires like its key. The HUD already
    // played the press, so it is not sent back as a key.
    for slot in std::mem::take(&mut g.hud_clicks) {
        if g.wheel_is_up() {
            continue;
        }
        if let Some(id) = g.bar.get(slot as usize).copied() {
            press(g, Press::Ability(id));
        }
    }
    // A buff right-clicked in the player's tray comes off, as SWTOR lets
    // the player cancel their own buffs (`cmdRemoveEffect`).
    for slot in std::mem::take(&mut g.hud_cancel_effects) {
        let found = g
            .world
            .auras_on(PLAYER)
            .find(|a| (openhero_state::hooks().aura_slot_id)(a.def.id, a.source, PLAYER) == slot)
            .map(|a| a.def.id);
        if let Some(id) = found {
            g.world.cancel_aura(PLAYER, id);
        }
    }
    if g.tactical.paused {
        // The camera still moves; the character holds still.
        let (facing, autorun) = (g.facing, g.autorun);
        steer(g, &frame, dt);
        (g.facing, g.autorun) = (facing, autorun);
        g.movement = (0.0, 0.0);
    } else {
        steer(g, &frame, dt);
        cover_hold.step(g);
        crate::tactical::keep_walking(g);
    }
    frame.stick_pace = stick_pace(g, &frame);
    g.frame = frame;
    if g.menu.open || g.flash_prefs_open {
        // The menu takes over: let go of everything held (running,
        // blocking, a held attack) as if each button were released.
        let_go(g);
        g.mapper.release_all();
        let released = g.mapper.finish(0.0);
        act(
            g,
            &Frame {
                released: released.released,
                ..default()
            },
        );
        g.movement = (0.0, 0.0);
        g.frame.stick_pace = None;
    }
}

/// The pace that the left stick's tilt gives the player in this frame. There
/// is none when the keys or Autoplay move the player, and a held combat sprint
/// goes before it. Call it after [`steer`]. The simulation step goes by
/// `Game::frame`, and so do the bodies.
fn stick_pace(g: &Game, f: &Frame) -> Option<f32> {
    f.stick_pace.filter(|_| {
        !g.steered
            && !g.menu.gameplay.autoplay
            && !g.world.unit(PLAYER).is_some_and(|u| u.action_sprinting)
    })
}

/// Makes the player's steps as long as the stick's pace asks for. Sprint and
/// other speed buffs stay on the player, so that a small tilt does not take
/// the Sprint buff off and put it back on. The sim moves everyone by whole
/// centimetres. What a step leaves over is kept in `rest` for the next one, so
/// that a slow walk keeps its speed and its direction.
fn walk_by_stick(w: &World, intents: &mut [(EntityId, Intent)], pace: f32, rest: &mut [f32; 2]) {
    let full = w.speed_of(PLAYER) as f32;
    if full <= 0.0 {
        return;
    }
    let speed = viewer::pace::speed(pace, full);
    for (who, intent) in intents {
        if let Intent::Move { x, y } = intent
            && *who == PLAYER
        {
            for (share, rest) in [x, y].into_iter().zip(rest.iter_mut()) {
                let wanted = *share * speed + *rest;
                *rest = wanted - wanted.round();
                *share = wanted.round() / full;
            }
        }
    }
}

/// The player wants to rearrange the ability wheel. It closes without using
/// anything, and its edit mode opens in the next frame.
fn ask_to_edit_wheel(g: &mut Game) {
    g.ability_wheel.cancel();
    g.wheel_places.edit_asked = true;
}

/// Something else takes the gamepad while the game holds a button of it.
/// Everything the gamepad holds is let go, and nothing comes of it: no charged
/// attack, no ability from the wheel and none on the ground. The keyboard and
/// the mouse keep the actions they hold in the mapper.
fn lose_pad(g: &mut Game) {
    g.ability_wheel.cancel();
    if g.action_ground_held.take().is_some() {
        g.ground_aim = None;
        g.ground_point = None;
    }
    let_go(g);
    g.mapper.release_pad();
}

/// Whether the player's gamepad layout opens the menu with this button alone.
fn opens_menu(profiles: &[input::Profile], button: input::PadButton) -> bool {
    let plain = input::Binding {
        source: Source::Pad(button),
        when: input::Modifiers::NONE,
    };
    profiles
        .get(input::options::PAD)
        .is_some_and(|pad| pad.binds.get(&plain) == Some(&Action::Menu))
}

/// Keys and buttons while the options screen is open: they move through
/// it, or (rebinding) become the new binding. None reach the game. `pad` has
/// no presses while a menu above this screen has the gamepad.
#[allow(clippy::too_many_arguments)]
pub fn menu_input(
    g: &mut Game,
    keys: &ButtonInput<KeyCode>,
    mouse: &ButtonInput<MouseButton>,
    pad: &openhero_state::PadFrame,
    commands: &mut Commands,
    mut players: Option<&mut TestPlayers>,
    mut builder: Option<&mut TestBodyBuilder>,
    area: Option<&AreaMaterials>,
    bodies: &Query<(Entity, &Body)>,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
    _exit: &mut MessageWriter<AppExit>,
) {
    // Only presses after the rebind began count, not the one that began it.
    let awaiting = g.menu.awaiting.is_some();
    let mut navs = vec![];
    let mut captured = None;
    for k in keys.get_just_pressed() {
        let nav = match k {
            KeyCode::ArrowUp => Some(Nav::Up),
            KeyCode::ArrowDown => Some(Nav::Down),
            KeyCode::ArrowLeft => Some(Nav::Left),
            KeyCode::ArrowRight => Some(Nav::Right),
            KeyCode::Enter | KeyCode::NumpadEnter => Some(Nav::Select),
            KeyCode::Escape => Some(Nav::Back),
            _ => None,
        };
        match (awaiting, nav) {
            (true, Some(Nav::Back)) | (false, Some(_)) => navs.extend(nav),
            (true, _) => {
                captured = captured.or(Some((Source::Key(key_name(*k)), Modifiers::default())))
            }
            _ => {}
        }
    }
    if awaiting {
        for (b, i) in [
            (MouseButton::Left, 0),
            (MouseButton::Right, 1),
            (MouseButton::Middle, 2),
        ] {
            if mouse.just_pressed(b) {
                captured = captured.or(Some((Source::Mouse(i), Modifiers::default())));
            }
        }
    }
    for b in &pad.screen {
        use input::PadButton as P;
        if !awaiting {
            navs.extend(match b {
                P::DPadUp => Some(Nav::Up),
                P::DPadDown => Some(Nav::Down),
                P::DPadLeft => Some(Nav::Left),
                P::DPadRight => Some(Nav::Right),
                P::South => Some(Nav::Select),
                P::East | P::Start => Some(Nav::Back),
                _ => None,
            });
            continue;
        }
        // Start cancels a rebind. Every other button can be bound, except the
        // left trigger. `Menu::capture` keeps only the modifiers the pad's
        // profile uses.
        let held = match b {
            P::Start => {
                navs.push(Nav::Back);
                continue;
            }
            P::LeftTrigger => continue,
            P::RightTrigger => Modifiers::default(),
            _ => pad.held,
        };
        captured = captured.or(Some((Source::Pad(*b), held)));
    }
    if let Some((source, held)) = captured {
        g.menu.capture(source, held, &mut g.mapper.profiles);
    }
    let mut starting = false;
    for n in navs {
        match g.menu.nav(n, &mut g.mapper.profiles) {
            Outcome::Closed => {
                close_menu(g);
                return;
            }
            Outcome::StyleChanged => {
                let style = g.menu.style;
                (openhero_state::hooks().set_style)(g, style, true);
            }
            Outcome::ActionRulesChanged => {
                g.world
                    .set_rules(openhero_state::action_rules(g.style, &g.menu.gameplay));
            }
            Outcome::PlayerChanged => {
                switch_test_player(
                    commands,
                    players.as_deref_mut(),
                    builder.as_deref_mut(),
                    area,
                    bodies,
                    g,
                    meshes,
                    materials,
                    images,
                );
            }
            Outcome::AreaChanged if !starting => {
                // The bounty hunter's ship, loaded in place of this area
                // while the game runs (`area_switch`).
                starting = switch_to_bounty_hunter(commands, g, players.as_deref());
                if starting {
                    close_menu(g);
                    return;
                }
            }
            Outcome::AreaChanged => {}
            Outcome::OpenCreator => {
                close_menu(g);
                commands.insert_resource(openhero_state::CreatorRequest);
                return;
            }
            Outcome::OpenSpawner => {
                close_menu(g);
                commands.insert_resource(openhero_state::OpenRequest);
                return;
            }
            Outcome::RemoveEnemies => {
                commands.insert_resource(openhero_state::RemoveRequest);
            }
            // The cloth step reads the setting from the menu every frame.
            Outcome::ClothChanged | Outcome::SimPopChanged => {}
            // `occlude` reads prop detail from the menu, and `sync_shadow_settings`
            // reads shadow quality from the menu.
            Outcome::PropDetailChanged | Outcome::ShadowQualityChanged => {}
            // The sim step reads the setting from the menu every tick.
            Outcome::AutoplayChanged => {
                if !g.menu.gameplay.autoplay {
                    g.movement = (0.0, 0.0);
                }
            }
            Outcome::GodModeChanged => {
                let god = g.menu.gameplay.god_mode;
                if let Some(me) = g.world.units.iter_mut().find(|u| u.id == PLAYER) {
                    me.god_mode = god;
                    if god {
                        me.hp = me.max_hp;
                    }
                }
            }
            Outcome::LoadoutChanged => {
                let loadout = g.menu.gameplay.loadout_key();
                g.log.push(format!("loadout: {loadout}"));
                commands.insert_resource(LoadoutRequest);
            }
            Outcome::HudLayoutChanged => {
                (openhero_state::hooks().request_hud_layout)(commands, g.menu.hud_profile);
            }
            Outcome::HudScaleChanged => {
                (openhero_state::hooks().request_hud_scale)(commands, g.menu.hud_scale_value());
            }
            Outcome::Stay => {}
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn swap_player_model(
    mut commands: Commands,
    mut players: Option<ResMut<TestPlayers>>,
    mut builder: Option<ResMut<TestBodyBuilder>>,
    area: Option<Res<AreaMaterials>>,
    bodies: Query<(Entity, &Body)>,
    mut game: ResMut<Game>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    commands.remove_resource::<PlayerModelRequest>();
    switch_test_player(
        &mut commands,
        players.as_deref_mut(),
        builder.as_deref_mut(),
        area.as_deref(),
        &bodies,
        &mut game,
        &mut meshes,
        &mut materials,
        &mut images,
    );
}

pub fn handle_open_picker(
    mut commands: Commands,
    shared_install: Option<Res<viewer::SharedInstall>>,
    mut game: ResMut<Game>,
) {
    commands.remove_resource::<area_stream::OpenPickerRequest>();
    open_picker(&mut commands, shared_install.as_deref(), &mut game);
}

/// The test area (the bounty hunter's ship), loaded in this run.
pub fn restart_test_area(
    mut commands: Commands,
    mut game: ResMut<Game>,
    players: Option<Res<TestPlayers>>,
) {
    commands.remove_resource::<TestAreaRequest>();
    switch_to_bounty_hunter(&mut commands, &mut game, players.as_deref());
}

/// Shows the options screen's chosen body at the player's feet and hides
/// whichever body carried `Body(PLAYER)` before, test model or placeholder.
// One body swap's job: the record, the two body resources, and the asset
// collections it fills.
#[allow(clippy::too_many_arguments)]
pub fn switch_test_player(
    commands: &mut Commands,
    players: Option<&mut TestPlayers>,
    builder: Option<&mut TestBodyBuilder>,
    area: Option<&AreaMaterials>,
    bodies: &Query<(Entity, &Body)>,
    g: &mut Game,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) {
    let index = g.menu.player;
    let Some(players) = players else {
        g.menu.note = "Player models are only built in an area.".into();
        return;
    };
    if players.active == Some(index) {
        return;
    }
    let Some(slot) = players.slots.get(index) else {
        return;
    };
    let label = slot.label.clone();
    let record = slot.record.clone();
    let entity = match slot.body {
        Some(entity) => entity,
        None => {
            let (Some(builder), Some(area)) = (builder, area) else {
                g.menu.note = "Test models need an area the viewer has loaded.".into();
                return;
            };
            let TestBodyBuilder {
                catalog,
                sets,
                clip_names,
                library,
            } = builder;
            let Some(entity) = dress_player(
                commands,
                g,
                &area.install,
                catalog,
                sets,
                clip_names,
                library,
                meshes,
                materials,
                images,
                &record,
            ) else {
                g.menu.note = format!("Could not build {label}.");
                return;
            };
            players.slots[index].body = Some(entity);
            entity
        }
    };
    let shown = bodies
        .iter()
        .find(|(old, body)| body.0 == PLAYER && *old != entity)
        .map(|(old, _)| old);
    for (old, body) in bodies {
        if body.0 == PLAYER && old != entity && Some(old) != shown {
            commands.entity(old).remove::<Body>();
            commands.entity(old).try_insert(Visibility::Hidden);
        }
    }
    let feet = g
        .world
        .unit(PLAYER)
        .map(|unit| to_bevy(unit.position))
        .unwrap_or(Vec3::ZERO);
    commands.entity(entity).insert((
        Body(PLAYER),
        Visibility::Inherited,
        Transform::from_translation(feet),
    ));
    // The old look stays until the new one can be drawn. Choosing the shown
    // body again ends a change that is still waiting.
    viewer::look_swap::LookSwap::new(
        entity,
        shown.unwrap_or(entity),
        viewer::look_swap::Retire::Hide,
    )
    .start::<Body>(commands);
    players.active = Some(index);
    g.log.push(format!("player model: {label}"));
}

/// The area picker's keys: typing part of a name narrows the list, Backspace
/// erases a letter, up and down choose, PageUp and PageDown move a page, Home
/// and End go to the ends, and Enter loads the map the cursor is on. Loading
/// starts a second viewer with `OPENHERO_AREA` set and leaves, the way the
/// options screen starts the bounty hunter's ship. Esc clears the filter, and
/// quits once there is nothing to clear.
// Bevy system parameters are resources, not one argument list.
#[allow(clippy::too_many_arguments)]
pub fn picker(
    mut commands: Commands,
    picker: Option<ResMut<viewer::chooser::Picker>>,
    area_play: Option<Res<AreaPlay>>,
    shared_install: Option<Res<viewer::SharedInstall>>,
    keys: Res<ButtonInput<KeyCode>>,
    mut typed: MessageReader<KeyboardInput>,
    mut game: ResMut<Game>,
    drawn: Res<viewer::drawn::DrawnFrames>,
    mut exit: MessageWriter<AppExit>,
    mut frames: Local<u32>,
) {
    let Some(mut picker) = picker else { return };
    // `OPENHERO_PICKER_CHOOSE=<text>`: a test run types the text into the
    // filter on the picker's 30th frame and presses Enter on the first row.
    *frames += 1;
    let scripted = *frames == 30
        && match std::env::var("OPENHERO_PICKER_CHOOSE") {
            Ok(text) if !text.is_empty() => {
                picker.clear();
                picker.type_text(&text);
                true
            }
            _ => false,
        };
    for input in typed.read() {
        if input.state != ButtonState::Pressed {
            continue;
        }
        // The on-screen keyboard of a gamepad sends the same messages, so
        // Backspace is read here too. A key that carries text has a character
        // to add. Enter and Tab carry control characters only, which the
        // filter drops.
        if input.key_code == KeyCode::Backspace {
            if !input.repeat {
                picker.erase();
            }
        } else if let Some(text) = &input.text {
            picker.type_text(text);
        }
    }
    if keys.just_pressed(KeyCode::ArrowUp) {
        picker.step(-1);
    }
    if keys.just_pressed(KeyCode::ArrowDown) {
        picker.step(1);
    }
    if keys.just_pressed(KeyCode::PageUp) {
        picker.page(-1);
    }
    if keys.just_pressed(KeyCode::PageDown) {
        picker.page(1);
    }
    if keys.just_pressed(KeyCode::Home) {
        picker.first();
    }
    if keys.just_pressed(KeyCode::End) {
        picker.last();
    }
    if keys.just_pressed(KeyCode::Escape) && !picker.clear() && !picker.close_spawn_menu() {
        if area_play.is_some() {
            commands.remove_resource::<viewer::chooser::Picker>();
            commands.remove_resource::<Picking>();
        } else {
            exit.write(AppExit::Success);
        }
    }
    if scripted || keys.just_pressed(KeyCode::Enter) || keys.just_pressed(KeyCode::NumpadEnter) {
        if picker.in_spawn_menu() {
            if let Some((area, taxi)) = picker.chosen_spawn() {
                commands.remove_resource::<viewer::chooser::Picker>();
                commands.remove_resource::<Picking>();
                let line = match &taxi {
                    Some(t) => format!("Opening {} at {}", area.label(), t.name),
                    None => format!("Opening {}", area.label()),
                };
                game.log.push(line);
                let choice = AreaChoice {
                    id: area.id,
                    spawn: taxi,
                };
                if area_play.is_some() {
                    let name = area.name;
                    commands.queue(move |world: &mut bevy::ecs::world::World| {
                        viewer_area::area_switch::switch_area(world, choice, Some(name));
                    });
                } else {
                    begin_load(&mut commands, &drawn, choice, Some(&area.name));
                }
            }
        } else if let Some(area) = picker.chosen().cloned() {
            if !scripted {
                let taxis = shared_install
                    .as_deref()
                    .map(|install| swtor_world::areas::taxi_points(&install.0, &area.id))
                    .unwrap_or_default();
                if !taxis.is_empty() {
                    picker.open_spawn_menu(area, taxis);
                    return;
                }
            }
            // The pick loads in this window: the picker goes, and the loading
            // screen comes up in its place.
            commands.remove_resource::<viewer::chooser::Picker>();
            commands.remove_resource::<Picking>();
            let choice = AreaChoice {
                id: area.id.clone(),
                spawn: None,
            };
            game.log.push(format!("Opening {}", area.label()));
            if area_play.is_some() {
                let name = area.name;
                commands.queue(move |world: &mut bevy::ecs::world::World| {
                    viewer_area::area_switch::switch_area(world, choice, Some(name));
                });
            } else {
                begin_load(&mut commands, &drawn, choice, Some(&area.name));
            }
        }
    }
}

/// Starts a second viewer in the bounty hunter's ship, carrying the chosen
/// body and class over. The caller exits once this returns true.
/// Changes to the bounty hunter's ship as a test scene, without starting
/// the program again: the player keeps their look, as a bounty hunter, and
/// the ship opens clean (no conversation or screenshot run carried over).
pub fn switch_to_bounty_hunter(
    commands: &mut Commands,
    g: &mut Game,
    players: Option<&TestPlayers>,
) -> bool {
    viewer_area::area_switch::lend_bounty_hunter();
    if let Some(record) = players.and_then(TestPlayers::record) {
        viewer::run_env::set("OPENHERO_PLAYER", record);
    }
    for key in [
        "OPENHERO_CNV",
        "OPENHERO_DEMO",
        "OPENHERO_DEMO_SHIP",
        "OPENHERO_SHOT",
        "OPENHERO_APPEARANCE",
    ] {
        viewer::run_env::remove(key);
    }
    g.menu.note = "Loading the bounty hunter ship...".into();
    let choice = viewer_area::area_stream::AreaChoice {
        id: BOUNTY_HUNTER_SHIP.to_string(),
        spawn: None,
    };
    commands.queue(move |world: &mut bevy::ecs::world::World| {
        viewer_area::area_switch::switch_area(
            world,
            choice,
            Some("the bounty hunter's ship".into()),
        );
    });
    true
}

pub fn close_menu(g: &mut Game) {
    g.menu.open = false;
    if std::mem::take(&mut g.menu.dirty) {
        (openhero_state::hooks().save_profiles)(g);
    }
}

/// Whether an NPC is a taxi pad's droid: a creature spawner named for its
/// pad (`taxi_<area>_<place>_pad`).
pub fn is_taxi_droid(n: &Npc) -> bool {
    n.name.to_ascii_lowercase().starts_with("taxi")
        || n.record.to_ascii_lowercase().contains(".taxi")
}

/// The square of the distance between two places, in centimetres.
fn apart_squared(a: [i32; 3], b: [i32; 3]) -> i64 {
    (0..3)
        .map(|i| (i64::from(a[i]) - i64::from(b[i])).pow(2))
        .sum()
}

/// The square of how far away an NPC may be to be talked to, in centimetres.
fn talk_reach_squared() -> i64 {
    // The sim counts in centimetres.
    let reach = (viewer::tune::Talk::current().interact_reach * 100.0) as i64;
    reach * reach
}

/// A taxi droid within interaction reach, by its index in `Game::npcs`: the
/// one the player clicked, or else the nearest.
fn near_taxi_droid(g: &Game) -> Option<usize> {
    let me = g.world.unit(PLAYER)?;
    let reach = talk_reach_squared();
    // The distance goes first, because the name test allocates.
    let there = |n: &Npc| {
        apart_squared(n.stands_at(), me.position) <= reach && !n.phased_out && is_taxi_droid(n)
    };
    if let Some(i) = g.picked_npc
        && g.npcs.get(i).is_some_and(there)
    {
        return Some(i);
    }
    g.npcs
        .iter()
        .enumerate()
        .filter(|(_, n)| there(n))
        .min_by_key(|(_, n)| apart_squared(n.stands_at(), me.position))
        .map(|(i, _)| i)
}

/// The posts whose NPC is up as an enemy or lies dead: the spawner record and
/// the place of each. `Game::npcs` lists every creature's spawner, and one
/// that fights is picked by its unit instead, wherever it has gone.
fn fought_homes(g: &Game) -> impl Iterator<Item = (&str, [i32; 3])> {
    g.world
        .units
        .iter()
        .chain(&g.phased_units)
        .filter(|u| u.hostile || !u.alive())
        .filter_map(move |u| {
            let (spawner, _) = g.foe_spawners.get(&u.id)?;
            Some((spawner.as_str(), u.brain.as_ref()?.home))
        })
}

/// The posts whose NPC is up as an enemy or lies dead, by spawner record.
/// This is for looking at many NPCs at once.
pub fn fought_posts(g: &Game) -> std::collections::HashMap<&str, Vec<[i32; 3]>> {
    let mut posts = std::collections::HashMap::<&str, Vec<[i32; 3]>>::new();
    for (spawner, home) in fought_homes(g) {
        posts.entry(spawner).or_default().push(home);
    }
    posts
}

/// Whether `n` stands at one of the [`fought_posts`].
pub fn is_fought(posts: &std::collections::HashMap<&str, Vec<[i32; 3]>>, n: &Npc) -> bool {
    posts
        .get(n.record.as_str())
        .is_some_and(|homes| homes.contains(&n.position))
}

/// Whether `n` is an enemy that is not fighting yet: it answers the pointer
/// as one, not as somebody to talk to.
pub fn is_unarmed_foe(g: &Game, n: &Npc) -> bool {
    n.conversation.is_none()
        && n.vendor_packages.is_empty()
        && g.npc_attitudes
            .get(&n.record)
            .is_some_and(|(hostile, _)| *hostile)
}

/// The nearest conversational spawner anchor within interaction reach.
/// A destroyable object's model, by its spawner's place (metres): hidden
/// once the player has destroyed it ([`hide_destroyed`]).
pub use openhero_state::DestroyablePart;

/// Takes the models of the objects the player destroyed or harvested out of
/// the scene, and restores them if removed from `destroyed_spots` on respawn.
pub fn hide_destroyed(
    game: Res<Game>,
    mut parts: Query<(&DestroyablePart, &mut Visibility)>,
    mut seen: Local<usize>,
) {
    if game.destroyed_spots.len() == *seen {
        return;
    }
    *seen = game.destroyed_spots.len();
    for (part, mut vis) in &mut parts {
        let hidden = game
            .destroyed_spots
            .iter()
            .any(|s| Vec3::from(*s).distance(part.0) < 0.5);
        *vis = if hidden {
            Visibility::Hidden
        } else {
            Visibility::Inherited
        };
    }
}

#[derive(Debug, Clone)]
pub struct GatheringRespawn {
    pub id: u64,
    pub spot: [f32; 3],
    pub respawn_at_ms: u64,
}

#[derive(Default)]
pub struct GatheringRuntime {
    pub area: String,
    pub rules_loaded: bool,
    pub rules: swtor_story::crafting::CraftingRules,
    /// The list of all items, once the player has gathered something.
    items: Option<Arc<ItemCatalog>>,
    /// The worker that reads it while the player gathers for the first time.
    reading: Option<Task<Option<Arc<ItemCatalog>>>>,
    pub respawns: Vec<GatheringRespawn>,
    pub seed: u64,
}

impl GatheringRuntime {
    /// Has a worker read the list of all items, unless it is there.
    fn read_items(&mut self, install: &Arc<tor_vfs::Install>) {
        if self.items.is_none() && self.reading.is_none() {
            let install = install.clone();
            self.reading = Some(
                viewer::loaders::pool().spawn(async move { ItemCatalog::shared(&install).ok() }),
            );
        }
    }

    /// The list of all items. It waits for the worker if that is not done.
    fn items(&mut self, install: Option<&Arc<tor_vfs::Install>>) -> Arc<ItemCatalog> {
        if let Some(install) = install {
            self.read_items(install);
        }
        if let Some(reading) = self.reading.take() {
            self.items = block_on(reading);
        }
        self.items.clone().unwrap_or_default()
    }
}

pub fn tick_gathering_respawns(g: &mut Game, gathering: &mut GatheringRuntime) {
    let now = g.world.now;
    let mut i = 0;
    while i < gathering.respawns.len() {
        if gathering.respawns[i].respawn_at_ms <= now {
            let entry = gathering.respawns.swap_remove(i);
            g.destroyed_objects.remove(&entry.id);
            g.destroyed_spots.retain(|s| *s != entry.spot);
            if let Some(item) = g.interactables.iter_mut().find(|x| x.id == entry.id) {
                item.restricted = false;
            }
        } else {
            i += 1;
        }
    }
}

pub fn harvest_gathering_node(
    g: &mut Game,
    gathering: &mut GatheringRuntime,
    id: u64,
    spot: [f32; 3],
    skill: swtor_story::crafting::CrewSkill,
    settings_dir: Option<&std::path::Path>,
    char_id: &str,
    items: &ItemCatalog,
    commands: Option<&mut Commands>,
) -> Vec<String> {
    // The skill is written to disk at once, and nothing is saved during a
    // scene or before a story's opening one.
    if g.saves_held() {
        return Vec::new();
    }
    if !gathering.rules_loaded {
        gathering.rules = swtor_story::crafting::CraftingRules::load(std::path::Path::new(
            "data/crafting/rules.txt",
        ));
        gathering.rules_loaded = true;
    }
    let min_y = gathering.rules.gathering_yield_min.max(1);
    let max_y = gathering.rules.gathering_yield_max.max(min_y);
    gathering.seed = gathering
        .seed
        .wrapping_mul(6364136223846793005)
        .wrapping_add(g.world.now ^ id ^ 0x9e37_79b9_7f4a_7c15);
    let span = (max_y - min_y + 1) as u64;
    let count = min_y + (gathering.seed % span) as u32;
    let grade = swtor_story::crafting::grade_for_skill_level((g.player_level as u16) * 8);
    let rolled = swtor_story::placeables::harvest_materials_for_grade(
        items,
        skill,
        grade,
        count,
        gathering.seed,
    );
    let mut granted_fqns = Vec::with_capacity(rolled.len());
    for entry in rolled {
        granted_fqns.push(entry.fqn.clone());
    }
    if !granted_fqns.is_empty()
        && let Some(commands) = commands
    {
        (openhero_state::hooks().grant_bag_items)(commands, granted_fqns.clone());
    }

    if let Some(dir) = settings_dir {
        let mut state =
            swtor_story::crafting::CraftingState::load(dir, char_id).unwrap_or_default();
        let next_lvl = state.increment_skill(skill);
        let _ = state.save(dir, char_id);
        g.log.push(format!(
            "gathered {} x{} ({} {})",
            skill.display_name(),
            granted_fqns.len(),
            skill.display_name(),
            next_lvl
        ));
    } else {
        g.log.push(format!(
            "gathered {} x{}",
            skill.display_name(),
            granted_fqns.len()
        ));
    }

    if let Some(item) = g.interactables.iter_mut().find(|x| x.id == id) {
        item.restricted = true;
    }
    g.destroyed_objects.insert(id);
    g.destroyed_spots.push(spot);
    let respawn_ms = (gathering.rules.gathering_respawn_secs * 1000.0).round() as u64;
    gathering.respawns.push(GatheringRespawn {
        id,
        spot,
        respawn_at_ms: g.world.now.saturating_add(respawn_ms),
    });
    granted_fqns
}

pub fn interact_mailbox(
    g: &mut Game,
    settings_dir: Option<&std::path::Path>,
    char_id: &str,
    commands: Option<&mut Commands>,
) {
    let inbox = settings_dir
        .and_then(|dir| swtor_story::mail::MailInbox::load(dir, char_id).ok())
        .unwrap_or_default();

    let now = swtor_story::mail::now_secs();
    g.log.push(format!(
        "mailbox: {} message(s), {} unread",
        inbox.arrived(now).len(),
        inbox.unread_count(now)
    ));

    if let Some(commands) = commands {
        (openhero_state::hooks().open_mailbox_hud)(commands, inbox);
    }
}

/// Whether the player's missions keep `item` out of use (`None`: no mission
/// names it). Mission objects are usable only while a held mission's current
/// step has the player use or destroy them, as SWTOR offers them only then. A
/// door or a switch that opens one stays usable once its task is done: the
/// area forgets an opened door when it loads again, and the rest of the
/// mission can lie behind it.
pub fn mission_lock(
    missions: &swtor_story::quests::Missions,
    log: &sim::quests::Log,
    item: &play::interact::Interactable,
    switches: Option<&viewer_area::area_stream::AreaSwitches>,
) -> Option<bool> {
    if item.kind == play::interact::InteractableKind::LootChest
        || (missions.talks(&item.record).is_empty() && missions.kills(&item.record).is_empty())
    {
        return None;
    }
    let current = missions.current_use_target(log, &item.record)
        || missions.current_kill_target(log, &item.record)
        || missions.talk_undecided(log, &item.record);
    let way_through = item.kind == play::interact::InteractableKind::Door
        || switches.is_some_and(|s| s.0.contains(&item.record));
    Some(!(current || (way_through && missions.target_done(log, &item.record))))
}

/// Applies [`mission_lock`] to the area's objects; one destroyed stays out of
/// use. Looked at again when the log or the area's objects change. The
/// placeables phasing tracks get theirs from it (`sync_phase_visibility`),
/// with their own state's say.
pub fn mission_objects_usable(
    mut game: ResMut<Game>,
    mut index: ResMut<QuestIndex>,
    switches: Option<Res<viewer_area::area_stream::AreaSwitches>>,
    phased: Option<Res<openhero_state::phases::PhasedPlaceables>>,
    mut last: Local<Option<(sim::quests::Log, usize)>>,
) {
    if last
        .as_ref()
        .is_some_and(|(l, n)| *l == game.world.quests && *n == game.interactables.len())
    {
        return;
    }
    let Some(missions) = index.loaded() else {
        return;
    };
    let g = &mut *game;
    *last = Some((g.world.quests.clone(), g.interactables.len()));
    let log = &g.world.quests;
    for item in &mut g.interactables {
        // A mission's own speeder, cargo or databank is used as its other
        // objects are: only by its name does it look like a taxi or a bank.
        // The same goes for a decoration that a mission has the player use.
        if matches!(
            item.kind,
            play::interact::InteractableKind::Taxi
                | play::interact::InteractableKind::CargoHold
                | play::interact::InteractableKind::Mailbox
                | play::interact::InteractableKind::Vendor
                | play::interact::InteractableKind::Decoration
        ) && !item.record.contains(".taxi.")
            && !missions.talks(&item.record).is_empty()
        {
            item.kind = play::interact::InteractableKind::MissionObject;
        }
        if g.destroyed_objects.contains(&item.id) {
            item.restricted = true;
            continue;
        }
        if phased
            .as_deref()
            .is_some_and(|p| p.get_by_interactable(item.id).is_some())
        {
            continue;
        }
        if let Some(locked) = mission_lock(missions, log, item, switches.as_deref()) {
            item.restricted = locked;
        }
    }
}

// A door that a mission took away must not become solid again.
fn set_door_colliders_active(
    walk: &mut Walk,
    item: &play::interact::Interactable,
    door_colliders: Option<&viewer_area::area_stream::DynamicDoorColliders>,
) {
    if let Some(col_idx) = item.collider_index {
        std::sync::Arc::make_mut(&mut walk.collision)
            .set_instance_active(col_idx, item.closed && !item.phased_out);
    }
    if let Some(extras) = door_colliders.and_then(|m| m.0.get(&item.id)) {
        for &col_idx in extras {
            std::sync::Arc::make_mut(&mut walk.collision)
                .set_instance_active(col_idx, item.closed && !item.phased_out);
        }
    }
}

pub fn toggle_door_at(
    g: &mut Game,
    walk: &mut Walk,
    idx: usize,
    door_colliders: Option<&viewer_area::area_stream::DynamicDoorColliders>,
) {
    let Some(item) = g.interactables.get_mut(idx) else {
        return;
    };
    if item.kind != play::interact::InteractableKind::Door {
        return;
    }
    item.closed = !item.closed;
    set_door_colliders_active(walk, item, door_colliders);
    let state = if item.closed { "closed" } else { "opened" };
    g.log.push(format!("{state} {}", item.name));
}

pub fn apply_state_string_to_interactable(
    item: &mut play::interact::Interactable,
    state: &str,
    can_unlock: bool,
) {
    let lower = state.trim().to_ascii_lowercase();
    if let Some(closed) = swtor_story::placeables::state_is_closed_for(&item.record, &lower) {
        item.closed = closed;
        if !closed || lower == "closed" || lower == "active" || lower == "on" {
            item.restricted = false;
        } else if lower == "locked" {
            item.restricted = can_unlock;
        }
    } else if lower == "usable" {
        item.closed = false;
        item.restricted = false;
    } else if lower == "non usable" || lower == "non_usable" {
        item.closed = true;
        item.restricted = true;
    } else if lower == "off" {
        item.closed = true;
        item.restricted = false;
    } else if lower == "on" {
        item.closed = false;
        item.restricted = false;
    }
}

pub fn sync_hydra_placeable_states(
    g: &mut Game,
    walk: &mut Walk,
    door_colliders: Option<&viewer_area::area_stream::DynamicDoorColliders>,
    unlock_scripts: Option<&viewer_area::area_stream::AreaDoorUnlockScripts>,
    phase_state: Option<&openhero_state::phases::PhaseState>,
) {
    for item in &mut g.interactables {
        let state = phase_state
            .and_then(|ps| {
                object_state(&ps.0.placeable_states, &item.record, Some(item.id))
                    .or_else(|| {
                        item.record
                            .rsplit('.')
                            .next()
                            .and_then(|tail| ps.0.placeable_states.get(tail))
                    })
                    .or_else(|| {
                        ps.0.placeable_states.iter().find_map(|(k, v)| {
                            (viewer_area::hydra_runner::actors::target_matches(&item.record, k)
                                || viewer_area::hydra_runner::actors::target_matches(&item.name, k))
                            .then_some(v)
                        })
                    })
                    .cloned()
            })
            .or_else(|| viewer_area::hydra_runner::placeable_state(&item.record))
            .or_else(|| {
                item.record
                    .rsplit('.')
                    .next()
                    .and_then(viewer_area::hydra_runner::placeable_state)
            });
        let Some(state) = state else {
            continue;
        };
        let can_unlock = unlock_scripts.is_some_and(|u| {
            viewer_area::area_stream::door_has_unlock_script(&u.0, &item.record, &item.name)
        });
        apply_state_string_to_interactable(item, &state, can_unlock);
        set_door_colliders_active(walk, item, door_colliders);
    }
}

/// How far the player falls with nothing below before being put back, in
/// metres.
const VOID_FALL_M: f32 = 15.0;

/// A player who has got out of the area's geometry falls for ever, and a save
/// made on the way down brings them back there. With nothing left to land on
/// they go back to where they last stood, or when that isn't known (the save)
/// to the medical center nearest on the map.
fn put_back_from_the_void(g: &mut Game, walk: &mut Walk) {
    let feet = walk.motion.feet;
    if walk.motion.grounded
        || walk.motion.fall_distance < VOID_FALL_M
        || !walk.collision.nothing_below(&walk.body, feet)
    {
        return;
    }
    let across = |c: &[i32; 3]| {
        let at = to_bevy(*c);
        (at.x - feet.x).hypot(at.z - feet.z)
    };
    let back = walk.motion.last_ground.or_else(|| {
        g.med_centers
            .iter()
            .min_by(|a, b| across(a).total_cmp(&across(b)))
            .map(|c| {
                walk.collision
                    .spawn_feet(&walk.body, bevy_to_area(to_bevy(*c)))
            })
    });
    let Some(back) = back else {
        return;
    };
    info!("out of the world at {feet:?}: put back at {back:?}");
    g.log
        .push("you fell out of the world and were put back".into());
    walk.motion = viewer::collision::Motion {
        feet: back,
        ..Default::default()
    };
}

/// What [`near_object`] found.
struct NearObject {
    /// Its index in `Game::interactables`.
    index: usize,
    /// The object's own rules turn the player away ([`object_use::refusal`]).
    refused: bool,
    distance_m: f32,
}

/// The nearest object in reach that Interact looks for by itself: a mission
/// object, loot chest, terminal, area exit or unlocked door. The action camera
/// also looks for mailboxes and taxi pads, which a click uses in the classic
/// camera.
fn near_object(
    g: &Game,
    placeables: Option<&openhero_state::phases::PhasedPlaceables>,
) -> Option<NearObject> {
    let at = to_bevy(g.world.unit(PLAYER)?.position).to_array();
    let no_clicks = g.rig.mode == Mode::Action;
    g.interactables
        .iter()
        .enumerate()
        .filter(|(_, i)| {
            let clicked = matches!(
                i.kind,
                play::interact::InteractableKind::Mailbox | play::interact::InteractableKind::Taxi
            );
            !i.phased_out
                && ((no_clicks && clicked)
                    || matches!(
                    i.kind,
                    play::interact::InteractableKind::MissionObject
                        | play::interact::InteractableKind::LootChest
                        | play::interact::InteractableKind::Terminal
                        | play::interact::InteractableKind::AreaExit
                        | play::interact::InteractableKind::Door
                ))
        })
        .map(|(n, i)| (n, i, play::interact::resolve_hover(at, i)))
        // A locked object is not valid, and neither is one out of reach.
        .filter(|(.., h)| h.state == play::interact::CursorState::Valid)
        .map(|(index, i, h)| NearObject {
            index,
            refused: object_use::refusal(g, placeables, i.id).is_some(),
            distance_m: h.distance_m,
        })
        // An object the player may use comes before a nearer one they may not.
        .min_by(|a, b| {
            a.refused
                .cmp(&b.refused)
                .then(a.distance_m.total_cmp(&b.distance_m))
        })
}

/// Uses an object: a channel when its use takes time, else at once. An object
/// whose rules turn the player away only says why.
fn use_object(
    g: &mut Game,
    n: usize,
    walk: &mut Walk,
    door_colliders: Option<&viewer_area::area_stream::DynamicDoorColliders>,
    shared_install: Option<&viewer::SharedInstall>,
    shared_catalog: Option<&viewer::SharedCatalog>,
    placeables: Option<&openhero_state::phases::PhasedPlaceables>,
) {
    let Some(item) = g.interactables.get(n) else {
        return;
    };
    let (id, name, record, pos, channel_ms, kind) = (
        item.id,
        item.name.clone(),
        item.record.clone(),
        item.position,
        item.channel_ms,
        item.kind,
    );
    if let Some(why) = object_use::refusal(g, placeables, id) {
        g.log.push(why);
        return;
    }
    if let (Some(install), Some(catalog)) = (shared_install, shared_catalog) {
        let area_id = current_area_id();
        (openhero_state::hooks().run_on_interact)(
            &record,
            &area_id,
            &install.0,
            &catalog.0,
            Some(pos),
        );
    }
    if channel_ms > 0 {
        // The channel breaks when the feet leave this place, so it starts from
        // the feet too.
        let at = walk.feet(&g.world).map_or([0.0; 3], |v| v.to_array());
        g.interact_channel = Some(play::interact::InteractChannel::start(
            id,
            g.world.now,
            channel_ms,
            at,
        ));
        g.log.push(format!("activating {name}..."));
        info!("interact: using {name} for {channel_ms} ms");
        return;
    }
    match kind {
        play::interact::InteractableKind::Taxi => {
            (openhero_state::hooks().use_taxi_pad)(pos);
            g.log.push(format!("used {name}"));
        }
        play::interact::InteractableKind::Door => {
            toggle_door_at(g, walk, n, door_colliders);
            g.used_object = Some(id);
        }
        _ => g.used_object = Some(id),
    }
}

static PENDING_VENDOR_OPENS: std::sync::Mutex<Option<Npc>> = std::sync::Mutex::new(None);

/// Enqueues a vendor NPC whose shop window should open on the next HUD sync.
pub fn request_vendor_open(npc: Npc) {
    if let Ok(mut slot) = PENDING_VENDOR_OPENS.lock() {
        *slot = Some(npc);
    }
}

/// Takes any pending vendor NPC request for the HUD vendor module to open.
pub fn take_vendor_open() -> Option<Npc> {
    PENDING_VENDOR_OPENS
        .lock()
        .ok()
        .and_then(|mut slot| slot.take())
}

/// Returns true when interacting with `npc` should open a vendor shop rather
/// than dialogue.
pub fn npc_opens_vendor(_g: &Game, npc: &Npc) -> bool {
    !npc.vendor_packages.is_empty()
        && !is_taxi_droid(npc)
        && !(openhero_state::hooks().has_pending_intro)(&npc.name)
}

/// Whether `n` has something to say or to sell, and stands there to do it.
/// One a mission's step has phased out isn't there to talk to. Who plays the
/// story's intro need not have a conversation of their own.
fn talks_or_trades(g: &Game, n: &Npc) -> bool {
    (n.conversation.is_some()
        || !n.vendor_packages.is_empty()
        || (openhero_state::hooks().has_pending_intro)(&n.name))
        && !n.phased_out
        && !fought_homes(g).any(|(spawner, home)| spawner == n.record && home == n.position)
}

/// The NPC in reach who talks or trades: the one the player clicked, or else
/// the nearest.
pub fn near_npc(g: &Game) -> Option<&Npc> {
    near_npc_index(g).and_then(|i| g.npcs.get(i))
}

fn near_npc_index(g: &Game) -> Option<usize> {
    npc_within(g, talk_reach_squared(), g.picked_npc)
}

/// The nearest NPC to talk to or trade with in `reach`, a squared distance in
/// centimetres. `first` goes first when it is in reach.
fn npc_within(g: &Game, reach: i64, first: Option<usize>) -> Option<usize> {
    let me = g.world.unit(PLAYER)?;
    // The distance goes first, so the units are only looked through for an NPC
    // in reach.
    let there =
        |n: &Npc| apart_squared(n.stands_at(), me.position) <= reach && talks_or_trades(g, n);
    if let Some(i) = first
        && g.npcs.get(i).is_some_and(there)
    {
        return Some(i);
    }
    g.npcs
        .iter()
        .enumerate()
        .filter(|(_, n)| there(n))
        .min_by_key(|(_, n)| apart_squared(n.stands_at(), me.position))
        .map(|(i, _)| i)
}

/// How near to an NPC the player has to be, in centimetres, for a worker to
/// read what the NPC says.
const TALK_AHEAD_REACH: i64 = 1_200;

/// Has a worker read the conversation of the NPC that the player walks up to
/// or points at, so that the game does not stand still when the talk opens.
/// It looks 4 times a second.
pub fn read_talk_ahead(
    game: Res<Game>,
    mut ahead: ResMut<viewer_talk::TalkAhead>,
    install: Option<Res<viewer::SharedInstall>>,
    catalog: Option<Res<viewer::SharedCatalog>>,
    time: Res<Time<Real>>,
    mut next: Local<f64>,
) {
    let now = time.elapsed_secs_f64();
    let (Some(install), Some(catalog)) = (install, catalog) else {
        return;
    };
    if now < *next || game.talk.is_some() {
        return;
    }
    *next = now + 0.25;
    let pointed = match hovered() {
        Some(Pick::Npc(i)) => Some(i),
        _ => game.picked_npc,
    };
    let reach = TALK_AHEAD_REACH * TALK_AHEAD_REACH;
    if let Some(npc) = npc_within(&game, reach, pointed).and_then(|i| game.npcs.get(i))
        && let Some(conversation) = &npc.conversation
    {
        ahead.read(&game, conversation, &install.0, &catalog.0);
    }
}

/// Whether `id` is a dead enemy with something left to take, as the pointer
/// sees it ([`click_target`]).
fn can_loot(g: &Game, id: EntityId) -> bool {
    g.corpse_loot.get(&id).is_some_and(Option::is_none)
        && g.world.unit(id).is_some_and(|u| !u.alive())
}

/// Whether the crosshair decides what the Interact key uses: the action
/// camera is on and holds the mouse.
fn crosshair_aims(g: &Game) -> bool {
    g.rig.mode == Mode::Action && !g.rig.cursor_free
}

/// What the crosshair is on, when the player can use it from here. `over` is
/// what it is on ([`hovered`]), and `Game::hover` has the distance. An object
/// comes with whether its rules turn the player away.
fn crosshair_target(
    g: &Game,
    placeables: Option<&openhero_state::phases::PhasedPlaceables>,
    over: Option<Pick>,
    taxis: bool,
) -> Option<(InteractTarget, bool)> {
    if !crosshair_aims(g) {
        return None;
    }
    let (over, hover) = (over?, g.hover?);
    match over {
        Pick::Unit(_) => None,
        Pick::Corpse(id) => (hover.distance_m <= play::interact::DEFAULT_INTERACT_REACH_M
            && can_loot(g, id))
        .then_some((InteractTarget::Corpse(id), false)),
        Pick::Npc(i) => {
            let n = g.npcs.get(i)?;
            (hover.distance_m <= viewer::tune::Talk::current().interact_reach
                && (talks_or_trades(g, n) || (taxis && !n.phased_out && is_taxi_droid(n))))
            .then_some((InteractTarget::Npc(i), false))
        }
        Pick::Interactable(i) => {
            // The list can have changed since the crosshair was looked at.
            let item = g.interactables.get(i).filter(|item| {
                item.id == hover.id && item.kind != play::interact::InteractableKind::Decoration
            })?;
            (hover.distance_m <= item.reach_m && !item.restricted && !item.phased_out).then(|| {
                let refused = object_use::refusal(g, placeables, item.id).is_some();
                (InteractTarget::Object(i), refused)
            })
        }
    }
}

/// The closest thing in reach that the player can use: an NPC who talks or
/// trades, a taxi droid, a corpse with loot or an object.
fn closest_target(
    g: &Game,
    placeables: Option<&openhero_state::phases::PhasedPlaceables>,
    taxis: bool,
) -> Option<InteractTarget> {
    let me = g.world.unit(PLAYER)?;
    let metres = |at: [i32; 3]| (apart_squared(at, me.position) as f32).sqrt() / 100.0;
    let reach = talk_reach_squared();
    let npcs = g
        .npcs
        .iter()
        .enumerate()
        .filter(|(_, n)| apart_squared(n.stands_at(), me.position) <= reach)
        .filter(|(_, n)| talks_or_trades(g, n) || (taxis && !n.phased_out && is_taxi_droid(n)))
        .map(|(i, n)| (metres(n.stands_at()), InteractTarget::Npc(i)));
    let corpses = g
        .world
        .units
        .iter()
        .filter(|u| u.id != PLAYER && can_loot(g, u.id))
        .map(|u| (metres(u.position), InteractTarget::Corpse(u.id)))
        .filter(|(away, _)| *away <= play::interact::DEFAULT_INTERACT_REACH_M);
    let object = near_object(g, placeables)
        .filter(|o| !o.refused)
        .map(|o| (o.distance_m, InteractTarget::Object(o.index)));
    npcs.chain(corpses)
        .chain(object)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, target)| target)
}

/// What Interact uses from where the player stands. `over` is what the
/// crosshair is on, and `taxis` is whether there is a taxi window to open.
///
/// The action camera uses what the crosshair is on, or else the closest thing.
/// The classic camera uses a taxi droid (the clicked one, or one in reach when
/// nobody there talks), then the NPC who was clicked or is nearest, and then
/// the nearest object. Something that would turn the player away is never the
/// target.
fn target_in_reach(
    g: &Game,
    placeables: Option<&openhero_state::phases::PhasedPlaceables>,
    over: Option<Pick>,
    taxis: bool,
) -> Option<InteractTarget> {
    if g.rig.mode == Mode::Action {
        let covers = interact_covers(g);
        return crosshair_target(g, placeables, over, taxis)
            .filter(|(target, refused)| !refused && !(covers && only_cover(g, *target)))
            .map(|(target, _)| target)
            .or_else(|| {
                (!covers)
                    .then(|| closest_target(g, placeables, taxis))
                    .flatten()
            });
    }
    let npc = near_npc_index(g);
    if taxis
        && let Some(droid) = near_taxi_droid(g)
        && (npc.is_none() || is_picked(g, &g.npcs[droid]))
    {
        return Some(InteractTarget::Npc(droid));
    }
    npc.map(InteractTarget::Npc).or_else(|| {
        near_object(g, placeables)
            .filter(|o| !o.refused)
            .map(|o| InteractTarget::Object(o.index))
    })
}

/// Whether `n` has the same spawner as the NPC the player clicked.
fn is_picked(g: &Game, n: &Npc) -> bool {
    g.picked_npc
        .and_then(|i| g.npcs.get(i))
        .is_some_and(|picked| picked.record == n.record)
}

/// Whether Interact opens the taxi window at `n` and does not talk to it. In
/// the classic camera a droid with something to say is talked to, unless the
/// player clicked it.
fn opens_taxi(g: &Game, n: &Npc, taxis: bool) -> bool {
    taxis
        && is_taxi_droid(n)
        && (g.rig.mode == Mode::Action || is_picked(g, n) || !talks_or_trades(g, n))
}

/// Whether the Interact key takes cover now when the crosshair is on nothing
/// to use: the option is on, and the player is in a fight, is in cover or looks
/// at a cover spot. What is merely close by then does not get in the way.
pub fn interact_covers(g: &Game) -> bool {
    g.menu.gameplay.action_interact_covers
        && action_camera(g)
        && !g.rig.cursor_free
        && (g.cover_mark.is_some()
            || g.world.in_combat(PLAYER)
            || g.world.unit(PLAYER).is_some_and(|me| me.in_cover))
}

/// How near a mission object is to a cover spot when it counts as a part of
/// that cover, in metres.
const COVER_OBJECT_M: f32 = 3.0;

/// The mission object `target`, when it stands at the cover the player looks
/// at or is in. Chests, terminals, doors, corpses and people never count.
fn object_at_cover(g: &Game, target: InteractTarget) -> Option<&play::interact::Interactable> {
    let InteractTarget::Object(i) = target else {
        return None;
    };
    let item = g
        .interactables
        .get(i)
        .filter(|i| i.kind == play::interact::InteractableKind::MissionObject)?;
    let me = g.world.unit(PLAYER)?;
    let cover = if me.in_cover {
        me.position
    } else {
        sim::cover_place(g.world.cover_points.get(g.cover_mark?)?, me.position)
    };
    (to_bevy(cover).distance(Vec3::from(item.position)) <= COVER_OBJECT_M).then_some(item)
}

/// Whether the Interact key's marker stays away from `target`, so that the
/// cover it stands at shows the cover key only.
pub fn part_of_cover(g: &Game, target: InteractTarget) -> bool {
    object_at_cover(g, target).is_some()
}

/// Whether `target` is a mission object at the cover that has no ability of
/// its own to use it. The Interact key takes the cover then, not the object.
fn only_cover(g: &Game, target: InteractTarget) -> bool {
    object_at_cover(g, target).is_some_and(|item| item.use_ability.is_none())
}

/// Whether something keeps the player from using the world: a menu, a
/// conversation, the character creator, a defeat or the ability wheel. The
/// HUD's windows are not in here ([`interact`] says why).
fn interact_held_back(g: &Game) -> bool {
    g.menu.open
        || g.flash_prefs_open
        || g.talk.is_some()
        // A scene that still fades in. Leaving it undoes what happens in it.
        || g.scene.open().is_some()
        || g.creating
        || g.defeat.is_some()
        || g.wheel_is_up()
        || g.world.unit(PLAYER).is_none_or(|u| !u.alive())
}

/// What the Interact key would use now. `None` when nothing in reach can be
/// used, and while a window or anything else covers the game.
pub fn interact_target(
    g: &Game,
    placeables: Option<&openhero_state::phases::PhasedPlaceables>,
) -> Option<InteractTarget> {
    if interact_held_back(g) || g.flash_window_open {
        return None;
    }
    let taxis = openhero_state::hooks().flash_hud_compiled;
    target_in_reach(g, placeables, hovered(), taxis)
}

/// Writes [`interact_target`] into the game once a frame, for the marker over
/// the target. It runs after the world has moved, so the indices in it fit the
/// lists the HUD then reads.
pub fn update_interact_target(
    mut game: ResMut<Game>,
    phased_placeables: Option<Res<openhero_state::phases::PhasedPlaceables>>,
    flash_input: Option<Res<openhero_state::FlashInputState>>,
    picker: Option<Res<viewer::chooser::Picker>>,
) {
    let covered = picker.is_some() || flash_input.is_some_and(|f| f.charselect_active);
    let target = if covered {
        None
    } else {
        interact_target(&game, phased_placeables.as_deref())
    };
    // Writing marks the whole game as changed, so it is done only for a change.
    if game.interact_target != target {
        game.interact_target = target;
    }
}

/// A left click in the classic camera targets what is under the cursor, as
/// in SWTOR: an enemy or another unit becomes the target, and an NPC or an
/// interactable becomes the one Interact talks to. The action camera's
/// left button attacks, so it picks nothing there.
///
/// The left button also turns the camera while it is held, so a click is a
/// press and release with the mouse kept still: a drag turns the camera and
/// picks nothing, as in SWTOR.
#[allow(clippy::too_many_arguments)]
pub fn click_target(
    mut game: ResMut<Game>,
    mouse: Res<ButtonInput<MouseButton>>,
    motion: Res<AccumulatedMouseMotion>,
    mut press_left: Local<Option<f32>>,
    mut press_right: Local<Option<f32>>,
    mut walk: ResMut<Walk>,
    door_colliders: Option<Res<viewer_area::area_stream::DynamicDoorColliders>>,
    phased_placeables: Option<Res<openhero_state::phases::PhasedPlaceables>>,
    mut fx_sounds: Option<ResMut<viewer_bodies::fx::FxSoundQueue>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    camera: Query<(&Camera, &GlobalTransform), With<MainCamera>>,
) {
    /// How far the mouse may travel during a click, in pixels.
    const CLICK_SLOP: f32 = 6.0;
    let g = &mut *game;
    // A click with the ability wheel open is not on the world.
    let taken = g.hud_pointer || g.wheel_is_up();
    if mouse.just_pressed(MouseButton::Left) && !taken {
        *press_left = Some(0.0);
    } else if let Some(travel) = press_left.as_mut() {
        *travel += motion.delta.length();
    }
    if mouse.just_pressed(MouseButton::Right) && !taken {
        *press_right = Some(0.0);
    } else if let Some(travel) = press_right.as_mut() {
        *travel += motion.delta.length();
    }
    let left_clicked = mouse.just_released(MouseButton::Left)
        && press_left.take().is_some_and(|travel| travel <= CLICK_SLOP);
    let right_clicked = mouse.just_released(MouseButton::Right)
        && press_right
            .take()
            .is_some_and(|travel| travel <= CLICK_SLOP);
    if taken
        || (g.rig.mode == Mode::Action && g.rig.cursor_free)
        || g.menu.open
        || g.flash_prefs_open
        || g.talk.is_some()
        || g.creating
    {
        g.hover = None;
        set_hovered(None);
        return;
    }
    let (Ok(window), Ok((camera, at))) = (windows.single(), camera.single()) else {
        return;
    };
    // A test script's pointer (`mouse:x,y`), as a fraction of the window, or
    // the place on it where a spot in the world shows (`mouse:x,y,z`).
    if let Some(spot) = SCRIPT_POINTER_AT.lock().ok().and_then(|mut p| p.take())
        && let Ok(shows) = camera.world_to_viewport(at, spot)
        && let Ok(mut pointer) = SCRIPT_POINTER.lock()
    {
        let fraction = shows / Vec2::new(window.width(), window.height());
        info!(
            "pointer: {spot} shows at {:.4},{:.4}",
            fraction.x, fraction.y
        );
        *pointer = Some(fraction);
    }
    let scripted = SCRIPT_POINTER
        .lock()
        .ok()
        .and_then(|p| *p)
        .map(|f| f * Vec2::new(window.width(), window.height()));
    let Some(cursor) = scripted.or_else(|| {
        if g.rig.mode == Mode::Action {
            Some(Vec2::new(window.width() * 0.5, window.height() * 0.5))
        } else {
            window.cursor_position()
        }
    }) else {
        return;
    };
    let Ok(ray) = camera.viewport_to_world(at, cursor) else {
        return;
    };
    let (origin, dir) = (ray.origin, Vec3::from(ray.direction));
    // Closest distance from ray `(origin, dir)` to segment `[a, b]`, returning
    // `(distance_to_segment, along_ray)` when the closest point is in front of
    // the camera.
    let ray_segment = |a: Vec3, b: Vec3| -> Option<(f32, f32)> {
        let u = dir;
        let v = b - a;
        let w = origin - a;
        let a_dot = u.dot(u);
        let b_dot = u.dot(v);
        let c_dot = v.dot(v);
        let d_dot = u.dot(w);
        let e_dot = v.dot(w);
        let denom = a_dot * c_dot - b_dot * b_dot;
        let (mut s, mut t) = if denom > 1e-6 {
            let s = ((b_dot * e_dot - c_dot * d_dot) / denom).max(0.0);
            let t = (a_dot * e_dot - b_dot * d_dot) / denom;
            (s, t)
        } else {
            (0.0, (e_dot / c_dot.max(1e-6)).clamp(0.0, 1.0))
        };
        if t < 0.0 {
            t = 0.0;
            s = (-d_dot / a_dot).max(0.0);
        } else if t > 1.0 {
            t = 1.0;
            s = ((b_dot - d_dot) / a_dot).max(0.0);
        } else if s == 0.0 {
            t = (e_dot / c_dot.max(1e-6)).clamp(0.0, 1.0);
        }
        if s <= 0.0 {
            return None;
        }
        let p_ray = origin + u * s;
        let p_seg = a + v * t;
        Some((p_ray.distance(p_seg), s))
    };
    // What stands behind a wall is out of the pointer's reach, as it is out of
    // sight. An object's own model is solid round its middle, so the last of
    // the way to it does not count.
    let in_sight = |along: f32, pick: &Pick| {
        let own = match pick {
            Pick::Interactable(_) => 2.0,
            _ => 0.6,
        };
        let end = origin + dir * (along - own).max(0.0);
        let point = |v: Vec3| fmt_swtor::math::V3::new(v.x, v.y, v.z);
        !walk.collision.segment_blocked(point(origin), point(end))
    };
    // Everything that the pointer is over, with how far along the ray it is.
    let mut below: Vec<(f32, Pick)> = vec![];
    let mut offer_capsule = |a: Vec3, b: Vec3, radius: f32, pick: Pick| {
        if let Some((dist, along)) = ray_segment(a, b) {
            let hit_radius = radius.max(along * 0.025);
            if dist <= hit_radius {
                below.push((along, pick));
            }
        }
    };
    for u in g.world.units.iter().filter(|u| u.id != PLAYER) {
        let feet = walk
            .foes
            .get(&u.id)
            .map_or_else(|| to_bevy(u.position), |fw| area_to_bevy(fw.motion.feet));
        if u.alive() {
            offer_capsule(
                feet + Vec3::Y * 0.15,
                feet + Vec3::Y * 1.95,
                0.50,
                Pick::Unit(u.id),
            );
        } else if g.corpse_loot.get(&u.id).is_some_and(Option::is_none) {
            // Only a corpse with something to take answers the pointer.
            let p = feet + Vec3::Y * 0.35;
            offer_capsule(p, p + Vec3::Y * 0.05, 0.65, Pick::Corpse(u.id));
        }
    }
    let posts = fought_posts(g);
    for (i, n) in g.npcs.iter().enumerate() {
        if n.phased_out || is_fought(&posts, n) {
            continue;
        }
        let feet = to_bevy(n.stands_at());
        offer_capsule(
            feet + Vec3::Y * 0.15,
            feet + Vec3::Y * 1.95,
            0.50,
            Pick::Npc(i),
        );
    }
    for (i, item) in g.interactables.iter().enumerate() {
        if item.bounds.is_some()
            || item.kind == play::interact::InteractableKind::Decoration
            || item.phased_out
            || g.destroyed_objects.contains(&item.id)
            || (item.restricted && item.kind != play::interact::InteractableKind::Door)
        {
            continue;
        }
        let base = Vec3::from(item.position);
        offer_capsule(
            base + Vec3::Y * 0.2,
            base + Vec3::Y * 1.6,
            0.65,
            Pick::Interactable(i),
        );
    }
    for (i, item) in g.interactables.iter().enumerate() {
        let Some(bounds) = item.bounds else {
            continue;
        };
        if item.phased_out
            || item.kind == play::interact::InteractableKind::Decoration
            || g.destroyed_objects.contains(&item.id)
            || (item.restricted && item.kind != play::interact::InteractableKind::Door)
        {
            continue;
        }
        if let Some(along) = bounds.ray_hit(origin.to_array(), dir.to_array()) {
            below.push((along, Pick::Interactable(i)));
        }
    }
    // The pointer is on the nearest one in sight. A look at a far one takes
    // long, so the nearer ones are looked at first.
    let best = nearest_in_sight(below, in_sight);

    // Update contextual mouseover cursor hover state every frame.
    let player_pos = walk.feet(&g.world).map_or([0.0; 3], |v| [v.x, v.y, v.z]);
    set_hovered(best);
    g.hover = best.map(|pick| match pick {
        Pick::Unit(id) => {
            let pos = g
                .world
                .unit(id)
                .map_or([0.0; 3], |u| to_bevy(u.position).to_array());
            let dx = pos[0] - player_pos[0];
            let dy = pos[1] - player_pos[1];
            let dz = pos[2] - player_pos[2];
            let dist = (dx * dx + dy * dy + dz * dz).sqrt();
            let hostile = g.world.unit(id).is_some_and(|u| u.hostile);
            play::interact::HoverResult {
                id: u64::from(id.0),
                action: if hostile {
                    play::interact::CursorAction::Attack
                } else {
                    play::interact::CursorAction::Talk
                },
                state: if dist <= 30.0 {
                    play::interact::CursorState::Valid
                } else {
                    play::interact::CursorState::OutOfRange
                },
                distance_m: dist,
            }
        }
        Pick::Corpse(id) => {
            let pos = g
                .world
                .unit(id)
                .map_or([0.0; 3], |u| to_bevy(u.position).to_array());
            let dx = pos[0] - player_pos[0];
            let dy = pos[1] - player_pos[1];
            let dz = pos[2] - player_pos[2];
            let dist = (dx * dx + dy * dy + dz * dz).sqrt();
            play::interact::HoverResult {
                id: u64::from(id.0),
                action: play::interact::CursorAction::Loot,
                state: if dist <= play::interact::DEFAULT_INTERACT_REACH_M {
                    play::interact::CursorState::Valid
                } else {
                    play::interact::CursorState::OutOfRange
                },
                distance_m: dist,
            }
        }
        Pick::Npc(i) => {
            let pos = g
                .npcs
                .get(i)
                .map_or([0.0; 3], |n| to_bevy(n.stands_at()).to_array());
            let dx = pos[0] - player_pos[0];
            let dy = pos[1] - player_pos[1];
            let dz = pos[2] - player_pos[2];
            let dist = (dx * dx + dy * dy + dz * dz).sqrt();
            let reach = viewer::tune::Talk::current().interact_reach;
            let npc = g.npcs.get(i);
            let taxi = npc.is_some_and(is_taxi_droid);
            let vendor = npc.is_some_and(|n| !n.vendor_packages.is_empty() && !is_taxi_droid(n));
            play::interact::HoverResult {
                id: i as u64,
                action: if npc.is_some_and(|n| is_unarmed_foe(g, n)) {
                    play::interact::CursorAction::Attack
                } else if taxi {
                    play::interact::CursorAction::Taxi
                } else if vendor {
                    play::interact::CursorAction::Vendor
                } else {
                    play::interact::CursorAction::Talk
                },
                state: if dist <= reach {
                    play::interact::CursorState::Valid
                } else {
                    play::interact::CursorState::OutOfRange
                },
                distance_m: dist,
            }
        }
        Pick::Interactable(i) => play::interact::resolve_hover(player_pos, &g.interactables[i]),
    });

    if g.rig.mode == Mode::Action || (!left_clicked && !right_clicked) {
        return;
    }

    match best {
        Some(Pick::Unit(id)) => {
            g.picked_npc = None;
            g.soft.current = Some(id);
            g.queued.push(Intent::SetTarget(Some(id)));
            if right_clicked && g.world.unit(id).is_some_and(|u| u.hostile && u.alive()) {
                // SWTOR right-click on enemy: target and use basic attack.
                press(g, Press::Ability(g.basic));
            }
        }
        Some(Pick::Corpse(id)) => {
            if right_clicked {
                let reach = play::interact::DEFAULT_INTERACT_REACH_M;
                let dist = g.hover.map_or(f32::MAX, |h| h.distance_m);
                let name = g
                    .foe_names
                    .get(&id)
                    .cloned()
                    .unwrap_or_else(|| format!("#{}", id.0));
                if dist <= reach {
                    g.loot_request = Some(id);
                } else {
                    g.log.push(format!("{name} is out of range"));
                }
            }
        }
        Some(Pick::Npc(i)) => {
            // As SWTOR: a click targets, a click on the target talks to it.
            let again = left_clicked && g.picked_npc == Some(i);
            g.picked_npc = Some(i);
            g.soft.current = None;
            g.soft.locked = false;
            g.queued.push(Intent::SetTarget(None));
            if let Some(n) = g.npcs.get(i) {
                let line = format!("targeted {}", n.name);
                g.log.push(line);
            }
            if right_clicked || again {
                g.interact = true;
            }
        }
        Some(Pick::Interactable(i)) => {
            if right_clicked {
                let hover = play::interact::resolve_hover(player_pos, &g.interactables[i]);
                match hover.state {
                    play::interact::CursorState::Restricted => {
                        let name = g.interactables[i].name.clone();
                        g.log.push(format!("{name} is locked"));
                    }
                    play::interact::CursorState::OutOfRange => {
                        let name = g.interactables[i].name.clone();
                        g.log.push(format!("{name} is out of range"));
                    }
                    play::interact::CursorState::Valid => {
                        let id = g.interactables[i].id;
                        if let Some(why) = object_use::refusal(g, phased_placeables.as_deref(), id)
                        {
                            g.log.push(why);
                            return;
                        }
                        let item = &mut g.interactables[i];
                        if item.channel_ms > 0 {
                            g.interact_channel = Some(play::interact::InteractChannel::start(
                                item.id,
                                g.world.now,
                                item.channel_ms,
                                player_pos,
                            ));
                            g.log.push(format!("activating {}...", item.name));
                            info!("interact: using {} for {} ms", item.name, item.channel_ms);
                        } else if item.kind == play::interact::InteractableKind::Door {
                            let id = item.id;
                            let name = item.name.clone();
                            let pos = Vec3::from(item.position);
                            let door_locked = phased_placeables
                                .as_deref()
                                .and_then(|pp| pp.get_by_interactable(id))
                                .is_some_and(|e| {
                                    e.door_lock != openhero_state::phases::DoorLock::Unlocked
                                });
                            if door_locked {
                                g.log.push(format!("{name} is locked"));
                                if let Some(q) = fx_sounds.as_deref_mut() {
                                    q.0.push(viewer_bodies::fx::AttenuatedSoundEvent {
                                        start_event: "ui_door_locked".to_string(),
                                        stop_event: String::new(),
                                        gain: 1.0,
                                        fade_in: 0.0,
                                        fade_out: 0.1,
                                        is_3d: true,
                                        world_pos: Some(pos),
                                        source_entity: None,
                                        min_distance: 4.0,
                                        max_distance: 20.0,
                                        cutoff_distance: 25.0,
                                        volume_outside_cones: 1.0,
                                        delay: 0.0,
                                        always_play: true,
                                        owner: None,
                                    });
                                }
                            } else {
                                toggle_door_at(g, &mut walk, i, door_colliders.as_deref());
                                // A door a mission names (the council chamber's)
                                // is used too: its script or its task.
                                g.used_object = Some(id);
                            }
                        } else if item.kind == play::interact::InteractableKind::Taxi {
                            // SWTOR's taxi window (`taxi`).
                            (openhero_state::hooks().use_taxi_pad)(item.position);
                            g.log.push(format!("used {}", item.name));
                        } else {
                            g.used_object = Some(item.id);
                        }
                    }
                }
            } else {
                let name = g.interactables[i].name.clone();
                g.log.push(format!("selected {name}"));
            }
        }
        None => {
            if left_clicked {
                // SWTOR Deselect Target on Click Terrain.
                g.soft.current = None;
                g.soft.locked = false;
                g.picked_npc = None;
                g.queued.push(Intent::SetTarget(None));
            }
        }
    }
}

/// Where a test script puts the pointer for hovering, as a fraction of the
/// window (`OPENHERO_CHARSELECT_SCRIPT`'s `mouse:x,y`), without moving the
/// real one.
pub static SCRIPT_POINTER: std::sync::Mutex<Option<Vec2>> = std::sync::Mutex::new(None);

/// A spot in the world (metres) a test script points at, until the pointer is
/// there.
pub static SCRIPT_POINTER_AT: std::sync::Mutex<Option<Vec3>> = std::sync::Mutex::new(None);

/// What the mouse is over, for the hover glow (`hover_glow`).
static HOVERED: std::sync::Mutex<Option<Pick>> = std::sync::Mutex::new(None);

fn set_hovered(pick: Option<Pick>) {
    if let Ok(mut h) = HOVERED.lock() {
        *h = pick;
    }
}

/// What the mouse is over now.
pub fn hovered() -> Option<Pick> {
    HOVERED.lock().ok().and_then(|h| *h)
}

/// What a click picked.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pick {
    Unit(EntityId),
    Corpse(EntityId),
    Npc(usize),
    Interactable(usize),
}

/// The nearest of `below` that is in sight. Each one comes with its distance.
/// Of two at the same distance, the first one counts.
fn nearest_in_sight(
    mut below: Vec<(f32, Pick)>,
    in_sight: impl Fn(f32, &Pick) -> bool,
) -> Option<Pick> {
    below.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (_, pick) = below
        .into_iter()
        .find(|(along, pick)| in_sight(*along, pick))?;
    Some(pick)
}

pub use openhero_state::QuestIndex;

/// One death or interaction applied to the player's quest log, with a line
/// for each task finished, step reached or mission completed.
pub fn tick_missions(
    g: &mut Game,
    record: &str,
    interaction: bool,
    index: &mut QuestIndex,
    install: Option<&std::sync::Arc<tor_vfs::Install>>,
    catalog: Option<&std::sync::Arc<swtor_world::catalog::PrototypeCatalog>>,
) {
    tick_missions_since(g, record, interaction, None, index, install, catalog);
}

/// [`tick_missions`] for an object whose use has set off a script or a talk.
/// `before` is the quest log as the use found it. What the use has moved since
/// then does not count a second time
/// ([`swtor_story::quests::Missions::record_use`]).
pub fn tick_missions_since(
    g: &mut Game,
    record: &str,
    interaction: bool,
    before: Option<&sim::quests::Log>,
    index: &mut QuestIndex,
    install: Option<&std::sync::Arc<tor_vfs::Install>>,
    catalog: Option<&std::sync::Arc<swtor_world::catalog::PrototypeCatalog>>,
) {
    let (Some(install), Some(catalog)) = (install, catalog) else {
        return;
    };
    if index.missions.is_none() {
        // The saved log lives beside the settings, as it does for a
        // conversation, and is read here when no conversation opened first.
        if g.world.quests.is_empty()
            && let Some(text) = (openhero_state::hooks().quests_path)()
                .and_then(|p| std::fs::read_to_string(p).ok())
        {
            let (log, bad) = sim::quests::Log::from_text(&text);
            g.world.quests = log;
            for line in bad {
                g.log.push(format!("quests.txt: can't read {line:?}"));
            }
        }
        index.start(install.clone(), catalog.clone());
    }
    let started = std::time::Instant::now();
    let Some(missions) = index.missions() else {
        return;
    };
    let waited = started.elapsed().as_secs_f64();
    if waited > 0.05 {
        info!("perf: missions waited for {:.1} ms", waited * 1000.0);
    }
    if interaction {
        let objectives = missions.talks(record);
        info!(
            "missions: spoke to {record}: tasks on steps {:?}",
            objectives
                .iter()
                .map(|o| (
                    missions.by_index(o.mission).map_or("?", |m| m.label()),
                    o.step
                ))
                .collect::<Vec<_>>()
        );
    }
    let changes = if let Some(before) = before {
        missions.record_use(&mut g.world.quests, before, record, !interaction)
    } else if interaction && record.starts_with("plc.") {
        missions.record_interact(&mut g.world.quests, record)
    } else if interaction {
        missions.record_talk(&mut g.world.quests, record)
    } else {
        missions.record_kill(&mut g.world.quests, record)
    };
    // Kept at once, as SWTOR keeps a kill: quitting after the fight must
    // not take the mission back a step.
    let changed = !changes.is_empty();
    report_mission_changes(g, missions, changes);
    if changed {
        (openhero_state::hooks().save_quests)(g);
    }
}

static CURRENT_AREA_ID: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

pub fn set_current_area_id(area_id: &str) {
    if let Ok(mut current) = CURRENT_AREA_ID.lock()
        && *current != area_id
    {
        *current = area_id.to_string();
    }
}

fn current_area_id() -> String {
    CURRENT_AREA_ID
        .lock()
        .map(|s| s.clone())
        .unwrap_or_default()
}

const SPN_HYDRA_SCRIPT: u64 = 0x4000_000a_4fa1_4a23;
const NPC_HYDRA_SCRIPT: u64 = 0x4000_000a_4fa1_4a24;
pub(crate) const ENC_HYDRA_SCRIPT: u64 = 0x4000_000a_4fa1_4a26;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum EncounterKey {
    Group(u32),
    Fqn(String),
}

#[derive(Default)]
pub struct CombatHydraState {
    area: String,
    /// Which loading of the area this is for: a flashpoint started over
    /// loads the same area again, with its encounters not yet cleared.
    generation: u32,
    spawned_units: std::collections::HashSet<EntityId>,
    engaged_units: std::collections::HashSet<EntityId>,
    engaged_encounters: std::collections::HashSet<EncounterKey>,
    cleared_encounters: std::collections::HashSet<EncounterKey>,
    /// When to look again for characters without a unit who came.
    next_look: u64,
}

/// How often the game looks for characters without a unit who came and have a
/// script, in milliseconds.
const LOOK_FOR_ARRIVALS_MS: u64 = 250;

/// What a script calls the unit `who`. A placed character with a script of its
/// own has a name of its own, and the others go by their record.
fn script_name_of(g: &Game, who: EntityId) -> Option<String> {
    if who == PLAYER {
        return Some("player".to_string());
    }
    owners::owner_of_unit(who)
        .map(|(name, _)| name)
        .or_else(|| g.foe_spawners.get(&who).map(|(spn, _)| spn.clone()))
        .or_else(|| g.foe_records.get(&who).cloned())
}

/// Tells the scripts that `who` fights, under every name that they can use.
fn note_fighting(g: &Game, who: EntityId) {
    let spawner = g.foe_spawners.get(&who);
    let names = [
        owners::owner_of_unit(who).map(|(name, _)| name),
        spawner.map(|(spn, _)| spn.clone()),
        spawner.and_then(|(_, encounter)| encounter.clone()),
        g.foe_records.get(&who).cloned(),
    ];
    viewer_area::hydra_runner::actors::set_fighting(who.0, names.into_iter().flatten());
}

/// Runs `On Spawn` and the first `On Enter Idle` of the units who came since the
/// last time, whether anew or back to life.
pub(crate) fn greet_units(
    g: &Game,
    hydra_state: &mut CombatHydraState,
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    area_id: &str,
) {
    for unit in &g.world.units {
        let who = unit.id;
        if who == PLAYER || !unit.alive() || !hydra_state.spawned_units.insert(who) {
            continue;
        }
        // One whose body was only made again did not come anew.
        if owners::owner_of_unit(who).is_some_and(|(name, _)| !owners::comes(&name)) {
            continue;
        }
        let self_name = script_name_of(g, who);
        let ctx = actor_context_for_unit(g, who, self_name.as_deref());
        for script in unit_hydra_scripts(install, catalog, g, who) {
            for event in ["On Spawn", "On Enter Idle"] {
                viewer_area::hydra_runner::enqueue_event(
                    &script,
                    event,
                    area_id,
                    false,
                    ctx.clone(),
                );
            }
        }
    }
}

/// Runs the first events of the characters without a unit whose body is here
/// and whom the missions show.
pub(crate) fn greet_arrivals(g: &Game, area_id: &str) {
    for (name, owner) in owners::waiting() {
        let Some(npc) = g
            .npcs
            .iter()
            .find(|n| n.position == owner.place && n.record.eq_ignore_ascii_case(&owner.record))
        else {
            continue;
        };
        if npc.phased_out || !owners::comes(&name) {
            continue;
        }
        let ctx = owners::context(
            &name,
            Some(&name),
            Some(to_bevy(npc.stands_at()).to_array()),
        );
        for event in ["On Spawn", "On Enter Idle"] {
            viewer_area::hydra_runner::enqueue_event(
                &owner.script,
                event,
                area_id,
                false,
                ctx.clone(),
            );
        }
    }
}

fn actor_context_for_unit(
    g: &Game,
    who: EntityId,
    instigator: Option<&str>,
) -> viewer_area::hydra_runner::ActorContext {
    let self_actor = script_name_of(g, who);
    let self_pos = g.world.unit(who).map(|u| to_bevy(u.position).to_array());
    viewer_area::hydra_runner::ActorContext {
        self_actor: self_actor.clone(),
        object_self: self_actor,
        instigator: instigator.map(str::to_string),
        phase_owner: Some("player".to_string()),
        self_pos,
        ..Default::default()
    }
}

/// The name that a script calls the character `npc`.
fn script_name_of_npc(npc: &viewer::Npc) -> String {
    owners::owner_at(&npc.record, npc.position).map_or_else(|| npc.record.clone(), |(name, _)| name)
}

fn npc_hydra_scripts(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    npc: &viewer::Npc,
) -> Vec<String> {
    let record = npc.record.as_str();
    let mut out: Vec<String> = owners::owner_at(record, npc.position)
        .map(|(_, owner)| owner.script)
        .into_iter()
        .collect();
    if record.starts_with("spn.")
        && let Some(script) = hydra_script_ref_on(install, catalog, record, SPN_HYDRA_SCRIPT)
        && !out.contains(&script)
    {
        out.push(script);
    }
    if let Some(script) = hydra_script_ref_on(install, catalog, record, NPC_HYDRA_SCRIPT)
        && !out.contains(&script)
    {
        out.push(script);
    }
    out
}

/// Checks an ability record for a linked Hydra script reference (`Execute Hydra Hook`)
/// and returns `(script_fqn, hook_event)` if present.
fn ability_hydra_hook(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    ability_fqn: &str,
) -> Option<(String, String)> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<String, Option<(String, String)>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let key = ability_fqn.to_ascii_lowercase();
    if let Some(found) = cache.lock().ok()?.get(&key) {
        return found.clone();
    }
    let resolved = catalog
        .fields_by_name(install, ability_fqn)
        .ok()
        .and_then(|fields| {
            for f in &fields.fields {
                if let fmt_swtor::gom::fields::Value::Ref(id)
                | fmt_swtor::gom::fields::Value::Ref2(id) = f.value
                    && id != 0
                    && let Some(name) = catalog.name_by_id(install, id)
                    && name.starts_with("hyd.")
                {
                    return Some((name, "On Custom".to_string()));
                }
            }
            None
        });
    if let Ok(mut map) = cache.lock() {
        map.insert(key, resolved.clone());
    }
    resolved
}

pub(crate) fn hydra_script_ref_on(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    record_fqn: &str,
    field_id: u64,
) -> Option<String> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<(String, u64), Option<String>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let key = (record_fqn.to_ascii_lowercase(), field_id);
    if let Some(found) = cache.lock().ok()?.get(&key) {
        return found.clone();
    }
    let resolved = catalog
        .fields_by_name(install, record_fqn)
        .ok()
        .and_then(|fields| {
            let script_id = match swtor_world::catalog::field(&fields, field_id) {
                Some(
                    fmt_swtor::gom::fields::Value::Ref(id)
                    | fmt_swtor::gom::fields::Value::Ref2(id),
                ) if *id != 0 => *id,
                _ => return None,
            };
            let name = catalog.name_by_id(install, script_id).or_else(|| {
                catalog
                    .fields_and_name_by_id(install, script_id)
                    .ok()
                    .map(|(n, _)| n)
            })?;
            name.starts_with("hyd.").then_some(name)
        });
    if let Ok(mut map) = cache.lock() {
        map.insert(key, resolved.clone());
    }
    resolved
}

fn unit_hydra_scripts(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    g: &Game,
    who: EntityId,
) -> Vec<String> {
    let mut out: Vec<String> = owners::owner_of_unit(who)
        .map(|(_, owner)| owner.script)
        .into_iter()
        .collect();
    if let Some((spawner, _)) = g.foe_spawners.get(&who)
        && spawner.starts_with("spn.")
        && let Some(script) = hydra_script_ref_on(install, catalog, spawner, SPN_HYDRA_SCRIPT)
        && !out.contains(&script)
    {
        out.push(script);
    }
    if let Some(npc) = g.foe_records.get(&who)
        && let Some(script) = hydra_script_ref_on(install, catalog, npc, NPC_HYDRA_SCRIPT)
        && !out.contains(&script)
    {
        out.push(script);
    }
    out
}

fn encounter_hydra_script(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    g: &Game,
    who: EntityId,
) -> Option<String> {
    let enc = g.foe_spawners.get(&who)?.1.as_deref()?;
    hydra_script_ref_on(install, catalog, enc, ENC_HYDRA_SCRIPT)
}

fn encounter_key_for(
    unit: Option<&sim::Unit>,
    foe_spawners: &std::collections::HashMap<EntityId, (String, Option<String>)>,
    id: EntityId,
) -> Option<EncounterKey> {
    if let Some(group) = unit.and_then(|u| u.brain.as_ref().and_then(|b| b.aggro_group)) {
        return Some(EncounterKey::Group(group));
    }
    foe_spawners
        .get(&id)
        .and_then(|(_, enc)| enc.as_ref())
        .map(|enc| EncounterKey::Fqn(enc.to_ascii_lowercase()))
}

fn unit_matches_encounter(
    g: &Game,
    u: &sim::Unit,
    enc_fqn: Option<&str>,
    aggro_group: Option<u32>,
) -> bool {
    if let Some(group) = aggro_group {
        return u.brain.as_ref().and_then(|b| b.aggro_group) == Some(group);
    }
    enc_fqn.is_some_and(|fqn| {
        g.foe_spawners
            .get(&u.id)
            .and_then(|(_, e)| e.as_deref())
            .is_some_and(|e| e.eq_ignore_ascii_case(fqn))
    })
}

fn spawner_matches_encounter(
    spawner: &viewer::model::Spawner,
    enc_fqn: Option<&str>,
    aggro_group: Option<u32>,
    encounter_groups: Option<&std::collections::HashMap<u64, u32>>,
) -> bool {
    if let (Some(group), Some(inst), Some(groups)) =
        (aggro_group, spawner.encounter_instance, encounter_groups)
    {
        if let Some(&mapped_group) = groups.get(&inst) {
            return mapped_group == group;
        }
        if groups.values().any(|&g| g == group) {
            return false;
        }
    }
    enc_fqn.is_some_and(|fqn| {
        spawner
            .encounter
            .as_ref()
            .is_some_and(|e| e.fqn.eq_ignore_ascii_case(fqn))
    })
}

pub fn encounter_has_remaining_members(
    g: &Game,
    pending_npcs: &[viewer::model::Spawner],
    pending_enemies: Option<&crate::armory::PendingAreaEnemies>,
    dead_who: EntityId,
    enc_fqn: Option<&str>,
    aggro_group: Option<u32>,
) -> bool {
    if enc_fqn.is_none() && aggro_group.is_none() {
        return false;
    }
    g.phased_units.iter().any(|u| {
        u.id != dead_who && u.alive() && unit_matches_encounter(g, u, enc_fqn, aggro_group)
    }) || encounter_still_stands(
        g,
        pending_npcs,
        pending_enemies,
        dead_who,
        enc_fqn,
        aggro_group,
    )
}

/// Whether a spawner of the encounter has another foe on the way, so that its
/// last defeat is not yet the end of the fight.
fn encounter_refills(
    g: &Game,
    ledger: Option<&SpawnLedger>,
    enc_fqn: Option<&str>,
    aggro_group: Option<u32>,
) -> bool {
    ledger.is_some_and(|ledger| {
        ledger
            .refilling()
            .filter_map(|id| g.world.unit(id))
            .any(|u| unit_matches_encounter(g, u, enc_fqn, aggro_group))
    })
}

/// Fails the missions that name `who` as someone who must not die. A mission
/// that names the encounter fails when the last of it falls. This counts no
/// kill and gives no experience.
fn fail_missions_for_death(
    g: &mut Game,
    index: &mut QuestIndex,
    pending_npcs: &[viewer::model::Spawner],
    pending_enemies: Option<&crate::armory::PendingAreaEnemies>,
    ledger: Option<&SpawnLedger>,
    who: EntityId,
) {
    let (Some(record), Some(missions)) = (g.foe_records.get(&who).cloned(), index.loaded()) else {
        return;
    };
    let mut failed = missions.fail_for_death(&mut g.world.quests, &record);
    let encounter = g.foe_spawners.get(&who).and_then(|(_, e)| e.clone());
    if let Some(encounter) = encounter {
        let group = g
            .world
            .unit(who)
            .and_then(|u| u.brain.as_ref())
            .and_then(|b| b.aggro_group);
        let name = Some(encounter.as_str());
        if !encounter_still_stands(g, pending_npcs, pending_enemies, who, name, group)
            && !encounter_refills(g, ledger, name, group)
        {
            failed |= missions.fail_for_death(&mut g.world.quests, &encounter);
        }
    }
    if failed {
        info!("missions: the death of {record} failed a mission");
        (openhero_state::hooks().save_quests)(g);
    }
}

/// [`encounter_has_remaining_members`] without those the player's missions
/// keep out of the world: whether anyone of the encounter is left to defeat.
fn encounter_still_stands(
    g: &Game,
    pending_npcs: &[viewer::model::Spawner],
    pending_enemies: Option<&crate::armory::PendingAreaEnemies>,
    dead_who: EntityId,
    enc_fqn: Option<&str>,
    aggro_group: Option<u32>,
) -> bool {
    if g.world.units.iter().any(|u| {
        u.id != dead_who && u.alive() && unit_matches_encounter(g, u, enc_fqn, aggro_group)
    }) {
        return true;
    }
    let groups = pending_enemies.map(|pe| &pe.encounter_groups);
    if let Some(pe) = pending_enemies
        && (pe
            .queue
            .iter()
            .any(|(_, s)| spawner_matches_encounter(s, enc_fqn, aggro_group, groups))
            || pe
                .dormant
                .iter()
                .any(|(_, s, _)| spawner_matches_encounter(s, enc_fqn, aggro_group, groups)))
    {
        return true;
    }
    pending_npcs
        .iter()
        .any(|s| spawner_matches_encounter(s, enc_fqn, aggro_group, groups))
}

fn collect_change_hydra_hooks(
    missions: &swtor_story::quests::Missions,
    changes: &[swtor_story::quests::Change],
) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut last_step_by_mission: std::collections::HashMap<usize, i64> =
        std::collections::HashMap::new();
    for change in changes {
        match *change {
            swtor_story::quests::Change::Tick {
                mission,
                step,
                key,
                count,
                needed,
            } => {
                last_step_by_mission.insert(mission, step);
                if let Some(t) = missions
                    .by_index(mission)
                    .and_then(|m| m.tasks_at(step).iter().find(|t| t.key == key))
                {
                    if let Some(h) = &t.hydra_on_increment {
                        out.push(h.clone());
                    }
                    if count >= needed
                        && let Some(h) = &t.hydra_on_success
                    {
                        out.push(h.clone());
                    }
                }
            }
            swtor_story::quests::Change::Advanced { mission, from, to } => {
                last_step_by_mission.insert(mission, to);
                if let Some(m) = missions.by_index(mission) {
                    if let Some(h) = m.step(from).and_then(|s| s.hydra_on_success.as_ref()) {
                        out.push(h.clone());
                    }
                    if let Some(s) = m.step(to) {
                        if let Some(h) = &s.hydra_on_start {
                            out.push(h.clone());
                        }
                        for t in &s.tasks {
                            if let Some(h) = &t.hydra_on_start {
                                out.push(h.clone());
                            }
                        }
                    }
                }
            }
            swtor_story::quests::Change::Completed { mission } => {
                if let Some(step) = last_step_by_mission.get(&mission).copied()
                    && let Some(h) = missions
                        .by_index(mission)
                        .and_then(|m| m.step(step))
                        .and_then(|s| s.hydra_on_success.as_ref())
                {
                    out.push(h.clone());
                }
            }
        }
    }
    out
}

/// The log lines for what a kill, an interaction or an arrival did to the
/// player's missions.
pub fn report_mission_changes(
    g: &mut Game,
    missions: &swtor_story::quests::Missions,
    changes: Vec<swtor_story::quests::Change>,
) {
    let area_id = current_area_id();
    report_mission_changes_in_area(g, missions, changes, &area_id);
}

/// Same as [`report_mission_changes`], with an explicit area id for Hydra hooks.
pub fn report_mission_changes_in_area(
    g: &mut Game,
    missions: &swtor_story::quests::Missions,
    changes: Vec<swtor_story::quests::Change>,
    area_id: &str,
) {
    for (script, hook) in collect_change_hydra_hooks(missions, &changes) {
        let ctx = viewer_area::hydra_runner::ActorContext {
            instigator: Some("player".to_string()),
            phase_owner: Some("player".to_string()),
            ..Default::default()
        };
        viewer_area::hydra_runner::enqueue_event(&script, &hook, area_id, false, ctx);
    }
    for change in changes {
        let label = |mission| missions.by_index(mission).map_or("?", |m| m.label());
        let line = match change {
            swtor_story::quests::Change::Tick {
                mission,
                step,
                key,
                count,
                needed,
            } => {
                if count < needed {
                    continue;
                }
                let task = missions
                    .task_text(mission, step, key)
                    .unwrap_or("(no line)");
                format!("mission {}: {task}", label(mission))
            }
            swtor_story::quests::Change::Advanced { mission, from, to } => {
                format!(
                    "mission {}: step {from} done, now at step {to}",
                    label(mission)
                )
            }
            swtor_story::quests::Change::Completed { mission } => {
                let line = format!("mission {}: complete", label(mission));
                info!("{line}");
                g.log.push(line);
                if let Some(m) = missions.by_index(mission) {
                    (openhero_state::hooks().complete_mission_reward)(g, m, missions, (0, 0));
                }
                continue;
            }
        };
        info!("{line}");
        g.log.push(line);
    }
}

/// The Interact action uses what [`interact_target`] picks. No name is assumed
/// for an NPC's conversation: the area load follows the spawner -> NPC ->
/// conversation fields and keeps the resulting spec.
///
/// The target is picked again here and not read from `Game::interact_target`.
/// That one is from the end of the last frame, and since then the crosshair
/// has moved and a click may have picked another NPC. Both come from the same
/// rule, so the marker and the key agree.
///
/// A right click on an NPC comes through here too. It still works with one of
/// the HUD's windows open, because the player pointed at the NPC. The key also
/// works then in the classic camera, as in SWTOR. In the action camera it does
/// nothing, because a window has the mouse and no marker shows.
///
/// With nothing in reach to use, the key asks the holocom to answer a call.
#[allow(clippy::too_many_arguments)]
pub fn interact(
    mut game: ResMut<Game>,
    mut index: ResMut<QuestIndex>,
    mut walk: ResMut<Walk>,
    door_colliders: Option<Res<viewer_area::area_stream::DynamicDoorColliders>>,
    shared_install: Option<Res<viewer::SharedInstall>>,
    shared_catalog: Option<Res<viewer::SharedCatalog>>,
    phased_placeables: Option<Res<openhero_state::phases::PhasedPlaceables>>,
    flash_input: Option<Res<openhero_state::FlashInputState>>,
    mut ahead: Option<ResMut<viewer_talk::TalkAhead>>,
) {
    // The holocom takes this in the frame it is set. Without a HUD nobody
    // does, and an old press must not answer a later call.
    if game.answer_call {
        game.answer_call = false;
    }
    if !game.interact {
        return;
    }
    game.interact = false;
    let by_key = game.frame.pressed.contains(&Action::Interact);
    if interact_held_back(&game)
        || (by_key && game.flash_window_open && game.rig.mode == Mode::Action)
        || flash_input.is_some_and(|f| f.charselect_active)
    {
        return;
    }
    let placeables = phased_placeables.as_deref();
    let over = hovered();
    let taxis = openhero_state::hooks().flash_hud_compiled;
    // The NPC under the crosshair becomes the picked one, even one who has
    // nothing to say: a trainer is greeted below.
    if crosshair_aims(&game)
        && let Some(Pick::Npc(i)) = over
        && game
            .hover
            .is_some_and(|h| h.distance_m <= viewer::tune::Talk::current().interact_reach)
    {
        game.picked_npc = Some(i);
    }
    let aimed = crosshair_target(&game, placeables, over, taxis);
    let target = target_in_reach(&game, placeables, over, taxis);
    // The crosshair is on nothing to use, so the key takes cover. An object
    // that turns the player away still says why.
    if by_key
        && target.is_none()
        && interact_covers(&game)
        && aimed.is_none_or(|(on, _)| only_cover(&game, on))
    {
        cover_key(&mut game);
        return;
    }
    // With nobody to talk to, the picked NPC is greeted, unless the player
    // points at something else to use.
    if !matches!(target, Some(InteractTarget::Npc(_)))
        && aimed.is_none()
        && near_npc_index(&game).is_none()
    {
        crate::armory::greet_picked_npc(&game);
    }
    let npc = match target {
        Some(InteractTarget::Corpse(id)) => {
            game.loot_request = Some(id);
            return;
        }
        Some(InteractTarget::Npc(i)) => game.npcs[i].clone(),
        // An object that turns the player away is not a target, but it still
        // says why: the one under the crosshair, or else the nearest.
        Some(InteractTarget::Object(_)) | None => {
            let object = match (target, aimed) {
                (Some(InteractTarget::Object(n)), _)
                | (None, Some((InteractTarget::Object(n), _))) => Some(n),
                _ => near_object(&game, placeables).map(|o| o.index),
            };
            if let Some(n) = object {
                use_object(
                    &mut game,
                    n,
                    &mut walk,
                    door_colliders.as_deref(),
                    shared_install.as_deref(),
                    shared_catalog.as_deref(),
                    placeables,
                );
            }
            if target.is_none() && by_key {
                game.answer_call = true;
            }
            return;
        }
    };
    // A taxi's droid opens the taxi window, as using its pad does.
    if opens_taxi(&game, &npc, taxis) {
        let at = to_bevy(npc.stands_at()).to_array();
        if let (Some(install), Some(catalog)) =
            (shared_install.as_deref(), shared_catalog.as_deref())
        {
            let area_id = current_area_id();
            let ctx = viewer_area::hydra_runner::ActorContext {
                self_actor: Some(script_name_of_npc(&npc)),
                object_self: Some(script_name_of_npc(&npc)),
                instigator: Some("player".to_string()),
                phase_owner: Some("player".to_string()),
                self_pos: Some(at),
                ..Default::default()
            };
            for script in npc_hydra_scripts(&install.0, &catalog.0, &npc) {
                viewer_area::hydra_runner::enqueue_event(
                    &script,
                    "On Interact",
                    &area_id,
                    false,
                    ctx.clone(),
                );
            }
        }
        (openhero_state::hooks().use_taxi_pad)(at);
        game.log.push(format!("used {}", npc.name));
        return;
    }
    // Leaving the conversation undoes its greeting too.
    game.begin_scene();
    // Fire `On Interact` on the NPC's Hydra script when interacted with.
    if let (Some(install), Some(catalog)) = (shared_install.as_deref(), shared_catalog.as_deref()) {
        let area_id = current_area_id();
        let ctx = viewer_area::hydra_runner::ActorContext {
            self_actor: Some(script_name_of_npc(&npc)),
            object_self: Some(script_name_of_npc(&npc)),
            instigator: Some("player".to_string()),
            phase_owner: Some("player".to_string()),
            self_pos: Some(to_bevy(npc.stands_at()).to_array()),
            ..Default::default()
        };
        for script in npc_hydra_scripts(&install.0, &catalog.0, &npc) {
            viewer_area::hydra_runner::enqueue_event(
                &script,
                "On Interact",
                &area_id,
                false,
                ctx.clone(),
            );
        }
    }
    // A story intro the player left part way starts over from its
    // beginning, as SWTOR's do.
    if (openhero_state::hooks().reopen_intro)(
        &mut game,
        &npc.name,
        shared_install.as_deref().map(|s| &*s.0),
        shared_catalog.as_deref().map(|c| &*c.0),
    ) {
        return;
    }
    if npc_opens_vendor(&game, &npc)
        && !index
            .loaded()
            .is_some_and(|m| m.current_use_target(&game.world.quests, &npc.record))
    {
        request_vendor_open(npc.clone());
        return;
    }
    // A "speak to" task no conversation can test (it has no state) is done
    // as the talk starts, so the conversation opens at the step it leads to.
    if let Some(missions) = index.loaded() {
        let changes = missions.record_greeting(&mut game.world.quests, &npc.record);
        if !changes.is_empty() {
            info!("missions: greeted {}: {changes:?}", npc.record);
            report_mission_changes(&mut game, missions, changes);
            (openhero_state::hooks().save_quests)(&mut game);
        }
    }
    // Fire `On Converse` immediately before dialogue begins (spec §4.2).
    if let (Some(install), Some(catalog)) = (shared_install.as_deref(), shared_catalog.as_deref()) {
        let area_id = current_area_id();
        let ctx = viewer_area::hydra_runner::ActorContext {
            self_actor: Some(script_name_of_npc(&npc)),
            object_self: Some(script_name_of_npc(&npc)),
            instigator: Some("player".to_string()),
            phase_owner: Some("player".to_string()),
            self_pos: Some(to_bevy(npc.stands_at()).to_array()),
            ..Default::default()
        };
        for script in npc_hydra_scripts(&install.0, &catalog.0, &npc) {
            viewer_area::hydra_runner::enqueue_event(
                &script,
                "On Converse",
                &area_id,
                false,
                ctx.clone(),
            );
        }
    }
    // The conversation starts from the mission's step before the talk counts:
    // a "speak to" task ticks when it closes (`story::follow_conversations`),
    // or now when there is nothing to say.
    viewer_talk::open_npc_conversation_ahead(
        &mut game,
        &npc.name,
        npc.conversation.as_deref(),
        shared_install.as_deref().map(|s| &*s.0),
        shared_catalog.as_deref().map(|c| &*c.0),
        ahead.as_deref_mut(),
    );
    if let Some(talk) = &mut game.talk {
        talk.npc_position = Some(npc.stands_at());
    }
    if game.talk.is_none() {
        tick_missions(
            &mut game,
            &npc.record,
            true,
            &mut index,
            shared_install.as_deref().map(|s| &s.0),
            shared_catalog.as_deref().map(|c| &c.0),
        );
        (openhero_state::hooks().save_quests)(&mut game);
    }
}

/// How far from the character the crosshair, the next-target key and a lock
/// reach, in centimetres. It is measured between the bodies' edges, as an
/// ability's range is ([`sim::Unit::reaches`]).
const TARGET_REACH_CM: i32 = 4_000;

/// Whether the action style's camera and controls are in use. The style can
/// also be played with the classic camera.
pub fn action_camera(g: &Game) -> bool {
    g.rig.mode == Mode::Action && g.style == CombatStyle::Action
}

/// Whether the attack button makes light attacks and charges heavy ones. If
/// not, holding it repeats the basic attack.
fn charges_attacks(g: &Game) -> bool {
    action_camera(g) && g.world.rules.light_heavy
}

/// Whether a melee character holds the block button and can block at all.
fn guarding(g: &Game, f: &Frame) -> bool {
    action_camera(g) && g.world.rules.block && !ranged_basic(g) && f.held.contains(&Action::Block)
}

/// The basic attack, when each press of the attack button makes one of its
/// swings or fires one of its shots, and holding the button makes them all.
/// Melee and ranged characters have an option each.
fn one_swing_per_press(g: &Game) -> Option<play::AbilityId> {
    let play = &g.menu.gameplay;
    let on = if ranged_basic(g) {
        play.action_one_shot_per_press
    } else {
        play.action_one_swing_per_press
    };
    (action_camera(g) && on).then_some(g.basic)
}

/// The basic attack and the way the movement keys or the stick send its next
/// swing, when the player chose that.
fn swing_way(g: &Game) -> Option<(play::AbilityId, swing_ways::Way)> {
    (action_camera(g) && g.menu.gameplay.action_directional_swings && !ranged_basic(g)).then(|| {
        let (right, forward) = g.frame.movement;
        (g.basic, swing_ways::Way::of_keys(right, forward))
    })
}

/// Remembers a click that came too early for the next attack, for as long as
/// an ability pressed early is remembered.
fn remember_click(g: &mut Game) {
    let window = u64::from(g.menu.gameplay.ability_queue_ms.min(1_000));
    g.repeat.remember_click(g.world.now, window);
}

/// Drops a heavy attack that is charging, and a click that waits.
fn drop_charge(g: &mut Game) {
    g.repeat.forget_click();
    if g.attack_charge.cancel().is_some() {
        g.queued.push(Intent::HeavyChargeCancel);
    }
}

/// The attack button goes down, or a block ends while it is still held.
fn begin_attack(g: &mut Game) {
    if one_swing_per_press(g).is_some() && g.world.has_waiting_swings(PLAYER) {
        g.repeat.press_for_swing();
    } else if charges_attacks(g) {
        sync_attack_charge_tunables(g);
        g.attack_charge.press(g.world.now, ranged_basic(g));
    } else {
        g.repeat.press();
        if one_swing_per_press(g).is_some() {
            remember_click(g);
        }
    }
}

/// The block button goes down in the action camera. A ranged character aims
/// instead of blocking.
fn raise_guard(g: &mut Game, f: &Frame) {
    if ranged_basic(g) {
        g.action_weapon_drawn = true;
        g.queued.push(Intent::Aim(true));
    } else if g.world.rules.block {
        g.action_weapon_drawn = true;
        drop_charge(g);
        let frees = g.world.rules.break_free && player_is_cced(g);
        g.queued.push(if frees && f.held.contains(&Action::Attack) {
            Intent::BreakFree
        } else {
            Intent::Block(true)
        });
    }
}

/// A movement key goes down at `now_ms` of real time, after the mapper took
/// it. The second quick press of the same key rolls that way, as the camera
/// sees it, whichever other keys are held. W and S always move forward and
/// back, and the turn and strafe keys are the player's own bindings.
fn double_tap(g: &mut Game, key: KeyCode, now_ms: u64) {
    if !action_camera(g) || !g.world.rules.dodge || !g.menu.gameplay.action_double_tap_dodge {
        return;
    }
    let dir = match key {
        KeyCode::KeyW => (0, 1),
        KeyCode::KeyS => (0, -1),
        _ => match g.mapper.action_of(&Source::Key(key_name(key))) {
            Some(Action::TurnLeft | Action::StrafeLeft) => (-1, 0),
            Some(Action::TurnRight | Action::StrafeRight) => (1, 0),
            _ => return,
        },
    };
    if let Some((dx, dy)) = g.action_double_tap.tap(dir, now_ms) {
        drop_charge(g);
        let (x, y) = camera_relative(dx, dy, g.rig.yaw);
        g.queued.push(Intent::Dodge { x, y });
    }
}

/// Clears everything that only the action camera shows or remembers, when
/// the player enters or leaves it.
pub fn reset_action_camera(g: &mut Game) {
    g.action_ground_held = None;
    g.action_camera_shake = 0.0;
    g.action_camera_shake_phase = 0.0;
    g.action_hitstop_secs = 0.0;
    g.action_fov_kick.offset_deg = 0.0;
    g.action_soft_aim_yaw = None;
    g.action_reticle_pulse = 0.0;
    g.reticle_bloom = 0.0;
    g.cover_mark = None;
    g.free_shot = None;
    g.struck_along = None;
    g.action_double_tap.reset();
}

/// Moves the camera sideways to where the settings of the current camera put
/// it: over a shoulder in the action camera, and in the middle in the classic
/// one unless the player moved it.
fn ease_shoulder(g: &mut Game, dt: f32) {
    let offset = g.menu.gameplay.action_shoulder_offset.abs();
    g.rig
        .set_shoulder_offset(if g.menu.gameplay.action_shoulder_left {
            -offset
        } else {
            offset
        });
    g.rig.vertical_offset = g.menu.gameplay.action_vertical_offset;
    g.rig.plain_shoulder = g.menu.gameplay.camera_side_offset;
    g.rig.plain_vertical = g.menu.gameplay.camera_vertical_offset;
    g.rig.shoulder_swap_rate = viewer::tune::ActionMode::current().shoulder_swap_rate;
    // The aim zoom moves the camera on top of that ([`ease_aim_zoom`]).
    let side = g.aim_zoom.side;
    g.rig.shoulder -= side;
    g.rig.update_shoulder(dt);
    g.rig.shoulder += side;
}

/// Rolls the way the player moves, or backwards when they stand still.
fn roll(g: &mut Game) {
    drop_charge(g);
    let (x, y) = if g.movement == (0.0, 0.0) {
        camera_relative(0.0, -1.0, g.rig.yaw)
    } else {
        g.movement
    };
    g.queued.push(Intent::Dodge { x, y });
}

/// Ends the action style's block, aim, sprint, charge and held attack, when
/// something else takes the controls. It changes the player's unit itself
/// instead of queueing intents, because the sim stands still in a
/// conversation or on a loading screen. Calling it again changes nothing.
pub(crate) fn let_go(g: &mut Game) {
    if g.style != CombatStyle::Action {
        return;
    }
    g.queued.retain(|i| {
        !matches!(
            i,
            Intent::Block(true)
                | Intent::Aim(true)
                | Intent::Sprint(true)
                | Intent::HeavyChargeStart
        )
    });
    g.attack_charge.cancel();
    g.repeat.release();
    for held in [Action::Attack, Action::Block, Action::Sprint] {
        g.frame.held.remove(&held);
    }
    if let Some(me) = g.world.units.iter_mut().find(|u| u.id == PLAYER) {
        me.blocking = false;
        me.aiming = false;
        me.action_sprinting = false;
        me.heavy_charge_started_at = None;
    }
}

/// Whether a mouse click already has a use, so it is no key press: the
/// ability wheel is open, the action camera's cursor is free, or the click
/// confirms or cancels the action style's ground placement ([`ground_aim`]).
fn click_is_taken(g: &Game, button: MouseButton) -> bool {
    g.wheel_is_up()
        || (g.rig.mode == Mode::Action && g.rig.cursor_free)
        || (g.style == CombatStyle::Action
            && g.ground_aim.is_some()
            && matches!(button, MouseButton::Left | MouseButton::Right))
}

/// What the block button still held asks for this tick. A stun or a roll
/// ends a block or an aim, and it starts again when they are over. A block
/// that broke stays down until the next press. `busy`
/// is whether the player was stunned or rolling on the last tick.
fn hold_guard(g: &Game, busy: &mut bool) -> Option<Intent> {
    let me = g.world.unit(PLAYER)?;
    let was_busy = std::mem::replace(busy, me.staggered(g.world.now) || me.dodge.is_some());
    if *busy
        || !me.alive()
        || !action_camera(g)
        || g.rig.cursor_free
        || !g.frame.held.contains(&Action::Block)
    {
        return None;
    }
    if me.ranged_style {
        (!me.aiming && !me.action_sprinting).then_some(Intent::Aim(true))
    } else {
        (was_busy && !me.blocking && g.world.rules.block).then_some(Intent::Block(true))
    }
}

/// The cover key. In the action camera it goes to the marked spot, from
/// another spot too. With no mark it leaves cover, or crouches in place.
/// Elsewhere it is SWTOR's own key: the nearest spot, or crouch, or leave.
fn cover_key(g: &mut Game) {
    let me = g.world.unit(PLAYER);
    let order = if !action_camera(g) {
        CoverOrder::Toggle
    } else if let Some(spot) = g
        .cover_mark
        .filter(|_| me.is_some_and(|u| u.can_take_cover))
    {
        CoverOrder::Take(spot)
    } else if me.is_some_and(|u| u.in_cover) {
        CoverOrder::Leave
    } else {
        CoverOrder::Crouch
    };
    g.queued.push(Intent::Cover(order));
}

/// Keeps a player who ran into natural cover there. The keys they held while
/// they pressed the cover key would walk them straight out again, so those do
/// nothing until the player lets go of them.
#[derive(Default)]
pub struct CoverHold {
    spot: Option<usize>,
    held: bool,
}

impl CoverHold {
    /// One frame, after the keys were turned into movement.
    fn step(&mut self, g: &mut Game) {
        let spot = g
            .world
            .unit(PLAYER)
            .filter(|u| u.in_cover)
            .and_then(|u| u.cover_point);
        if spot != self.spot {
            self.held = spot.is_some();
            self.spot = spot;
            if self.held {
                g.autorun = false;
            }
        }
        self.held &= g.movement != (0.0, 0.0);
        if self.held {
            g.movement = (0.0, 0.0);
        }
    }
}

/// The way the player's body faces in natural cover: the way the cover does.
/// `None` out of it, and while the player aims, attacks or turns by hand.
fn cover_yaw(g: &Game) -> Option<f32> {
    let me = g.world.unit(PLAYER).filter(|u| u.in_cover)?;
    let facing = me.cover_facing_deg?;
    let turns = g.rig.mode == Mode::Classic && (g.mouse_steer || g.steer_keys.turn != 0.0);
    let busy = turns
        || g.menu.gameplay.autoplay
        || me.aiming
        || g.repeat.is_held()
        || me.heavy_charge_started_at.is_some()
        || me.caster.activating.is_some()
        || me.gcd_until > g.world.now;
    (!busy).then(|| (facing as f32).to_radians())
}

/// Turns `yaw` toward `to` by at most `most` radians, the short way round.
fn turn_toward(yaw: f32, to: f32, most: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    let delta = (to - yaw + PI).rem_euclid(TAU) - PI;
    (yaw + delta.clamp(-most, most)).rem_euclid(TAU)
}

/// Whether the ability wheel may be open now. A window, a menu, a
/// conversation, a defeat or a stun closes it, and it then uses nothing.
pub(crate) fn wheel_allowed(g: &Game) -> bool {
    g.menu.gameplay.ability_wheel
        && !g.wheel_places.edit_asked
        && !g.wheel_places.editing
        && !g.menu.open
        && !g.flash_prefs_open
        && !g.flash_window_open
        && g.talk.is_none()
        && g.defeat.is_none()
        && !g.creating
        && !player_is_cced(g)
}

/// Whether the player is currently hard crowd-controlled (stunned, knocked down,
/// or staggered) and eligible for Break Free.
fn player_is_cced(g: &Game) -> bool {
    let Some(me) = g.world.unit(PLAYER) else {
        return false;
    };
    let now = g.world.now;
    me.stunned_until > now
        || me.knocked_down_until > now
        || me.staggered_until > now
        || g.world.auras_on(PLAYER).any(|a| a.def.stun)
}

/// Classifies the player's loaded abilities into `play::bar::UmbrellaRole`s and
/// builds the Dual 5+1 bars from the quickbar whenever the bar pool is empty or
/// stale.
pub fn ensure_action_bars_populated(g: &mut Game) {
    let want_ids: Vec<AbilityId> = g.bar.to_vec();
    if !g.action_bar_pool.is_empty()
        && g.action_bar_pool.len() == want_ids.len()
        && g.action_bar_pool
            .iter()
            .zip(&want_ids)
            .all(|(m, id)| m.id == *id)
    {
        return;
    }
    let mut pool = Vec::with_capacity(want_ids.len());
    for (idx, &id) in want_ids.iter().enumerate() {
        let Some(def) = g.world.ability(id) else {
            continue;
        };
        let lower_name = name_of(id).to_ascii_lowercase();
        let is_execute = lower_name.contains("dispatch")
            || lower_name.contains("vicious throw")
            || lower_name.contains("takedown")
            || lower_name.contains("quickdraw")
            || lower_name.contains("assassinate")
            || lower_name.contains("spinning strike");
        let role = if def.interrupts > 0 {
            Some(play::bar::UmbrellaRole::Interrupt)
        } else if def.guard.is_some()
            || def.heal.is_some()
            || def.damage == 0 && def.cooldown >= 15_000
        {
            Some(play::bar::UmbrellaRole::Defensive)
        } else if !matches!(def.aoe, sim::AoE::None) || is_ground_ability(def) {
            Some(play::bar::UmbrellaRole::AreaDamage)
        } else if def.leap {
            Some(play::bar::UmbrellaRole::Mobility)
        } else if is_execute {
            Some(play::bar::UmbrellaRole::Execute)
        } else {
            Some(play::bar::UmbrellaRole::SingleTargetBurst)
        };
        let priority = (255usize.saturating_sub(idx * 4)).min(255) as u8;
        pool.push(play::bar::AbilityMeta { id, role, priority });
    }
    let mut bars = play::bar::ActionBars::from_quickbar(&want_ids);
    bars.swap_cooldown_ms = viewer::tune::ActionMode::current().bar_swap_cooldown_ms as u64;
    g.action_bars = bars;
    g.action_bar_pool = pool;
}

/// Whether a press of `ability` would do something now, and if not, why. The
/// quickbars, the rotation and the ability wheel can all ask this. An attack
/// that may go off without a target is not refused for the lack of one, or
/// for one it cannot strike.
pub fn check_press(g: &Game, ability: AbilityId) -> Result<(), Refusal> {
    let w = &g.world;
    match aim_for(g, ability) {
        aim @ Aim::Facing(_) if attacks_freely(g, ability) => {
            w.check_aim(PLAYER, ability, aim).map(|_| ())
        }
        _ => w.check(PLAYER, ability, w.unit(PLAYER).and_then(|u| u.target)),
    }
}

/// Whether a press of `ability` now sends an attack along the crosshair and
/// not at a target.
pub fn along_crosshair(g: &Game, ability: AbilityId) -> bool {
    attacks_freely(g, ability) && matches!(aim_for(g, ability), Aim::Facing(_))
}

/// What the one-button rotation would use now.
pub fn next_in_rotation(g: &Game) -> Option<AbilityId> {
    let view = g.world.view(PLAYER);
    if action_camera(g) && g.world.rules.free_aim {
        g.rotation.next(&FreeAimView { game: g, view })
    } else {
        g.rotation.next(&view)
    }
}

/// The rotation's view of the fight with free aim on. It differs from the
/// sim's own only for attacks that go off along the crosshair.
struct FreeAimView<'a> {
    game: &'a Game,
    view: sim::View<'a>,
}

impl play::rotation::View for FreeAimView<'_> {
    fn ready(&self, a: AbilityId) -> bool {
        if along_crosshair(self.game, a) {
            check_press(self.game, a).is_ok()
        } else {
            self.view.ready(a)
        }
    }
    fn in_range(&self, a: AbilityId) -> bool {
        along_crosshair(self.game, a) || self.view.in_range(a)
    }
    fn resource(&self) -> f32 {
        self.view.resource()
    }
    fn self_health(&self) -> f32 {
        self.view.self_health()
    }
    fn target_health(&self) -> Option<f32> {
        self.view.target_health()
    }
    fn has_buff(&self, b: AbilityId) -> bool {
        self.view.has_buff(b)
    }
    fn target_has_debuff(&self, d: AbilityId) -> bool {
        self.view.target_has_debuff(d)
    }
    fn enemies_near_target(&self) -> u32 {
        self.view.enemies_near_target()
    }
    fn busy(&self) -> bool {
        self.view.busy()
    }
}

struct SimUmbrellaCtx<'a> {
    game: &'a Game,
}

impl play::bar::UmbrellaContext for SimUmbrellaCtx<'_> {
    fn ready(&self, ability: AbilityId) -> bool {
        !matches!(
            check_press(self.game, ability),
            Err(Refusal::Cooling | Refusal::Locked | Refusal::Cost | Refusal::Stacks)
        )
    }

    fn in_range(&self, ability: AbilityId) -> bool {
        !matches!(
            check_press(self.game, ability),
            Err(Refusal::OutOfRange
                | Refusal::TooClose
                | Refusal::OutOfArc
                | Refusal::NoLineOfSight)
        )
    }

    fn target_health_pct(&self) -> Option<f32> {
        let w = &self.game.world;
        let u = w.unit(w.unit(PLAYER)?.target?)?;
        (u.max_hp > 0).then(|| (u.hp as f32 / u.max_hp as f32).clamp(0.0, 1.0))
    }
}

/// Syncs `AttackCharge` thresholds from `data/tuning/action.txt`.
fn sync_attack_charge_tunables(g: &mut Game) {
    let t = viewer::tune::ActionMode::current();
    g.attack_charge.tap_threshold_ms = t.light_tap_threshold_ms as u64;
    g.attack_charge.light_cooldown_ms = t.light_attack_cooldown_ms as u64;
    g.attack_charge.medium_min_ms = t.medium_attack_min_ms as u64;
    g.attack_charge.melee_full_ms = t.heavy_melee_charge_ms as u64;
    g.attack_charge.ranged_full_ms = t.heavy_ranged_charge_ms as u64;
}

/// The place that a quick key uses, counted from 0. The first bar has 12 quick
/// keys. The others are a gamepad's, with 4 each.
pub fn quick_key_place(bar: u8, slot: u8) -> usize {
    match bar {
        0 => slot as usize,
        _ => bar as usize * 4 + slot as usize,
    }
}

/// While the ability wheel is turned on, the quick keys use its places and not
/// the quickbar's. The wheel does not have to be open for that.
fn quick_keys_use_wheel(g: &Game) -> bool {
    g.menu.gameplay.ability_wheel && !g.wheel_places.now.is_empty()
}

/// The place on the wheel that a quick key uses. In the action style the two
/// bumpers together are quick key 6, as they are on its quickbar.
fn wheel_place(g: &mut Game, bar: u8, slot: u8, eso_dual_bar: bool) -> usize {
    if eso_dual_bar && bar == 0 && bumpers_are_six(g, slot) {
        5
    } else {
        quick_key_place(bar, slot)
    }
}

/// Uses what stands in a place of the ability wheel, as a press of a quickbar
/// slot would. `slot` is the quick key's own.
fn use_wheel_place(g: &mut Game, place: usize, slot: u8, camera: bool) {
    match g.wheel_places.now.get(place).copied() {
        Some(WheelSlot::Ability(id)) => {
            g.action_weapon_drawn = true;
            if camera
                && g.world.ability(id).is_some_and(is_ground_ability)
                && g.menu.gameplay.quick_cast_ground == input::options::QuickCastGround::Automatic
            {
                g.action_ground_held = Some((slot, id));
            }
            press(g, Press::Ability(id));
        }
        Some(WheelSlot::Items(kind)) => g.wheel_places.asked.push(kind),
        None => {}
    }
}

/// Where the quickbar shows the ability of a place on the wheel, counted from
/// 1. The quickbar plays its press there.
fn place_on_bar(g: &Game, place: usize, eso_dual_bar: bool) -> Option<u8> {
    let WheelSlot::Ability(id) = *g.wheel_places.now.get(place)? else {
        return None;
    };
    let at = if eso_dual_bar {
        let same = |s: &play::bar::BarSlot| *s == play::bar::BarSlot::Ability(id);
        g.action_bars.slots.iter().position(same)
    } else {
        g.bar.iter().position(|on_bar| *on_bar == id)
    };
    at.filter(|at| *at < 12).map(|at| at as u8 + 1)
}

/// Whether both bumpers are quick keys 4 and 5 and held together. On ESO's
/// gamepad that is the sixth slot. Two other buttons on these slots stay what
/// they are. A bumper that waits for a tap or a hold counts too, and it does
/// nothing by itself after this.
fn bumpers_are_six(g: &mut Game, slot: u8) -> bool {
    let chord = [3, 4].map(|slot| Some(Action::Slot { bar: 0, slot }));
    let bumpers = [input::PadButton::LeftBumper, input::PadButton::RightBumper].map(Source::Pad);
    let does = |b: &Source| g.mapper.action_of(b).or_else(|| g.mapper.tap_of(b));
    let does = [does(&bumpers[0]), does(&bumpers[1])];
    let six = matches!(slot, 3 | 4) && (does == chord || does == [chord[1], chord[0]]);
    if six {
        for bumper in &bumpers {
            g.mapper.use_up(bumper);
        }
    }
    six
}

/// A frame's actions, as intents and camera changes.
pub fn act(g: &mut Game, f: &Frame) {
    g.bar_keys.clear();
    let camera = action_camera(g);
    let wheel_open = g.ability_wheel.open;
    let eso_dual_bar =
        camera && g.menu.gameplay.action_bar_style == input::options::ActionBarStyle::EsoDual5Plus1;
    if eso_dual_bar {
        ensure_action_bars_populated(g);
    }
    for a in &f.pressed {
        // The open ability wheel holds these back. A gamepad still reports a
        // slot for a face button pressed with both bumpers held.
        if wheel_open
            && matches!(
                a,
                Action::Attack | Action::Bash | Action::Rotation | Action::Slot { .. }
            )
        {
            continue;
        }
        match *a {
            // The action camera belongs to the action style.
            Action::ToggleActionCamera if g.style == CombatStyle::Action => {
                let_go(g);
                reset_action_camera(g);
                g.rig.toggle();
            }
            Action::SwapShoulder if g.rig.mode == Mode::Action => {
                g.menu.gameplay.action_shoulder_left = !g.menu.gameplay.action_shoulder_left;
                g.rig.swap_shoulder();
            }
            Action::SwapShoulder => {
                let side = &mut g.menu.gameplay.camera_side_offset;
                *side = -*side;
            }
            Action::BarSwap if eso_dual_bar => {
                g.action_bars.swap_cooldown_ms =
                    viewer::tune::ActionMode::current().bar_swap_cooldown_ms as u64;
                if g.action_bars.swap(g.world.now) {
                    drop_charge(g);
                    if let (Some(ui_ev), _) = openhero_state::action_cue_events(
                        openhero_state::ActionSoundCue::BarSwapShift,
                    ) {
                        viewer::ui_sound::request(ui_ev);
                    }
                    let side = match g.action_bars.active {
                        play::bar::BarSide::Front => "Front Bar",
                        play::bar::BarSide::Back => "Back Bar",
                    };
                    g.log.push(format!("bar swap: {side}"));
                }
            }
            Action::Bash if g.world.rules.bash => {
                g.action_weapon_drawn = true;
                drop_charge(g);
                g.queued.push(Intent::Bash);
            }
            Action::BreakFree if g.world.rules.break_free => {
                g.action_weapon_drawn = true;
                g.queued.push(Intent::BreakFree);
            }
            Action::FreeCursor if g.rig.mode == Mode::Action => {
                g.rig.cursor_released = !g.rig.cursor_released;
            }
            Action::Interact => g.interact = true,
            Action::ToggleHud => g.hud_hidden = !g.hud_hidden,
            Action::FirstPerson => {
                let first_person = !g.menu.gameplay.first_person;
                g.menu.gameplay.first_person = first_person;
                g.log.push(
                    if first_person {
                        "first person on"
                    } else {
                        "first person off"
                    }
                    .into(),
                );
                (openhero_state::hooks().save_gameplay)(g);
            }
            Action::Menu => {
                if g.flash_hud {
                    g.escape = true;
                } else {
                    g.menu.toggle();
                }
            }
            Action::Rotation => {
                if eso_dual_bar {
                    g.action_weapon_drawn = true;
                    let ctx = SimUmbrellaCtx { game: g };
                    if let Some(id) = g.action_bars.resolve_slot(5, &g.action_bar_pool, &ctx) {
                        if g.world.ability(id).is_some_and(is_ground_ability)
                            && g.menu.gameplay.quick_cast_ground
                                == input::options::QuickCastGround::Automatic
                        {
                            g.action_ground_held = Some((5, id));
                        }
                        press(g, Press::Ability(id));
                    }
                } else {
                    press(g, Press::Rotation);
                }
            }
            Action::Attack => {
                if camera {
                    g.action_weapon_drawn = true;
                    if !guarding(g, f) {
                        begin_attack(g);
                    } else if g.world.rules.break_free && player_is_cced(g) {
                        g.queued.push(Intent::BreakFree);
                    } else if g.world.rules.bash {
                        drop_charge(g);
                        g.queued.push(Intent::Bash);
                    }
                    // Without the bash rule the click waits: the attack
                    // starts when the block ends, if the button is held.
                } else if g.tactical.paused {
                    press(g, Press::Ability(g.basic));
                } else {
                    g.repeat.press();
                }
            }
            Action::TacticalPause => crate::tactical::toggle_pause(g),
            Action::OrderCancel => {
                g.tactical.orders.remove_last();
            }
            Action::OrderClear => crate::tactical::cancel_all(g),
            Action::OrderFirst => {
                let last = g.tactical.orders.len().saturating_sub(1);
                g.tactical.orders.move_to(last, 0);
            }
            Action::PickPrevious => crate::tactical::pick(g, play::tactical::Pick::Cycle(-1)),
            Action::PickNext => crate::tactical::pick(g, play::tactical::Pick::Cycle(1)),
            Action::PickLeft => crate::tactical::pick(g, play::tactical::Pick::Card(-1)),
            Action::PickRight => crate::tactical::pick(g, play::tactical::Pick::Card(1)),
            Action::PickUse => crate::tactical::pick(g, play::tactical::Pick::Use),
            Action::Slot { bar, slot } if quick_keys_use_wheel(g) => {
                let place = wheel_place(g, bar, slot, eso_dual_bar);
                use_wheel_place(g, place, slot, camera);
                let on_bar = place_on_bar(g, place, eso_dual_bar);
                g.bar_keys.extend(on_bar.map(|n| (n, true)));
            }
            Action::Slot { bar, slot } => {
                g.action_weapon_drawn = true;
                if eso_dual_bar && bar == 0 && (slot as usize) < play::bar::SLOTS_PER_BAR {
                    // ESO gamepad chord: LeftBumper (slot 3) + RightBumper (slot 4)
                    // fires the 6th Ultimate/Signature slot (local slot 5).
                    let local_slot = if bumpers_are_six(g, slot) {
                        5
                    } else {
                        slot as usize
                    };
                    // The place on the quickbar that the player sees.
                    let place = g.action_bars.active.offset() + local_slot;
                    g.bar_keys.push((place as u8 + 1, true));
                    let ctx = SimUmbrellaCtx { game: g };
                    if let Some(id) =
                        g.action_bars
                            .resolve_slot(local_slot, &g.action_bar_pool, &ctx)
                    {
                        if g.world.ability(id).is_some_and(is_ground_ability)
                            && g.menu.gameplay.quick_cast_ground
                                == input::options::QuickCastGround::Automatic
                        {
                            g.action_ground_held = Some((slot, id));
                        }
                        press(g, Press::Ability(id));
                    }
                } else {
                    let i = quick_key_place(bar, slot);
                    if bar == 0 {
                        g.bar_keys.push((slot + 1, true));
                    }
                    if let Some(id) = g.bar.get(i).copied() {
                        if camera
                            && g.world.ability(id).is_some_and(is_ground_ability)
                            && g.menu.gameplay.quick_cast_ground
                                == input::options::QuickCastGround::Automatic
                        {
                            g.action_ground_held = Some((slot, id));
                        }
                        press(g, Press::Ability(id));
                    }
                }
            }
            Action::TargetNext | Action::TargetPrevious | Action::TargetNearest => {
                let me = g
                    .world
                    .unit(PLAYER)
                    .map_or([0.0; 3], |u| u.position.map(|v| v as f32));
                let step = if *a == Action::TargetPrevious { -1 } else { 1 };
                let current = if *a == Action::TargetNearest {
                    None
                } else {
                    g.soft.current
                };
                let fwd = g.rig.forward();
                let t = targeting::cycle_cone(
                    me,
                    fwd,
                    &candidates_within(&g.world, TARGET_REACH_CM),
                    current,
                    f32::INFINITY,
                    targeting::TAB_CONE_HALF_RAD,
                    step,
                );
                if t.is_some() {
                    g.picked_npc = None;
                }
                g.soft.current = t;
                if camera {
                    // Without a lock, an enemy away from the crosshair would
                    // drop on the next frame.
                    match t {
                        Some(t) => g.soft.lock_on(t),
                        None => g.soft.locked = false,
                    }
                }
                g.queued.push(Intent::SetTarget(t));
            }
            Action::TargetSelf => {
                g.picked_npc = None;
                g.soft.current = Some(PLAYER);
                g.queued.push(Intent::SetTarget(Some(PLAYER)));
            }
            Action::FocusTarget => {
                // The game's "swap focus and primary target": the target
                // becomes the focus, and the old focus, while it lives,
                // becomes the target.
                let cur = g.world.unit(PLAYER).and_then(|u| u.target);
                let old = g
                    .focus_target
                    .filter(|f| g.world.unit(*f).is_some_and(|u| u.alive()));
                g.focus_target = cur;
                g.picked_npc = None;
                g.soft.current = old;
                if camera {
                    // As for the next-target key: only a lock keeps an enemy
                    // that is away from the crosshair.
                    match old.filter(|t| g.world.unit(*t).is_some_and(|u| u.hostile)) {
                        Some(t) => g.soft.lock_on(t),
                        None => g.soft.locked = false,
                    }
                }
                g.queued.push(Intent::SetTarget(old));
                g.log.push(match cur {
                    Some(f) => format!("focus target set to #{}", f.0),
                    None => "focus target cleared".into(),
                });
            }
            Action::TakeCover => cover_key(g),
            Action::CameraReset => {
                g.rig.reset_behind(g.facing);
            }
            Action::AutoRun => {
                g.autorun = !g.autorun;
                g.log.push(
                    if g.autorun {
                        "autorun on"
                    } else {
                        "autorun off"
                    }
                    .into(),
                );
            }
            Action::LockTarget => {
                let before = g.soft.current;
                g.soft.toggle_lock();
                if g.soft.current != before {
                    // The lock moved to the enemy under the crosshair.
                    g.queued.push(Intent::SetTarget(g.soft.current));
                }
            }
            Action::ClearTarget => {
                g.soft.current = None;
                g.soft.locked = false;
                g.picked_npc = None;
                g.queued.push(Intent::SetTarget(None));
            }
            Action::Dodge => {
                if g.world.rules.dodge {
                    roll(g);
                }
            }
            Action::Jump => {
                // ESO gamepad chord: LeftTrigger (Block) + South (Jump) -> Roll Dodge.
                if camera && g.world.rules.dodge && f.held.contains(&Action::Block) {
                    roll(g);
                } else {
                    g.queued.push(Intent::Jump);
                }
            }
            Action::Holster => {
                g.holster = true;
                g.action_weapon_drawn = !g.action_weapon_drawn;
            }
            Action::Sit => g.sit = true,
            Action::FreeCursor => {}
            Action::Walk => {
                g.walking = !g.walking;
                g.log
                    .push(if g.walking { "walk on" } else { "walk off" }.into());
            }
            Action::Sprint => {
                if camera && g.world.rules.sprint {
                    g.queued.push(Intent::Sprint(true));
                } else {
                    g.sprinting = !g.sprinting;
                    g.log.push(
                        if g.sprinting {
                            "sprint on"
                        } else {
                            "sprint off"
                        }
                        .into(),
                    );
                }
            }
            // In the classic camera the right mouse button orbits; it only
            // blocks in the action camera (Q blocks in both).
            Action::Block if camera => raise_guard(g, f),
            Action::Block if !(g.rig.mode == Mode::Classic && g.orbit) => {
                g.queued.push(Intent::Block(true));
            }
            Action::AbilityWheel if !wheel_open && wheel_allowed(g) => {
                drop_charge(g);
                g.ability_wheel.open();
            }
            _ => {}
        }
    }
    for a in &f.released {
        match *a {
            // One button went up and another went down in the same frame, so
            // the player still holds it.
            Action::Attack | Action::Block | Action::Sprint if f.held.contains(a) => {}
            Action::Attack => {
                if charges_attacks(g) {
                    let basic = g.basic;
                    let attack_aim = swing_aim(g, basic);
                    let now = g.world.now;
                    if one_swing_per_press(g).is_some()
                        && g.attack_charge.is_pending_tap()
                        && !g.attack_charge.light_ready(now)
                    {
                        remember_click(g);
                    }
                    if let Some(ev) = g.attack_charge.release(now) {
                        match ev {
                            play::attack::AttackEvent::LightAttack => {
                                g.action_reticle_pulse = 1.0;
                                g.queued.push(Intent::LightAttack {
                                    ability: basic,
                                    aim: attack_aim,
                                });
                            }
                            play::attack::AttackEvent::MediumAttack { charge_ms, .. } => {
                                g.queued.push(Intent::HeavyAttack {
                                    ability: basic,
                                    aim: attack_aim,
                                    charge_ms,
                                    full: false,
                                });
                            }
                            play::attack::AttackEvent::FullHeavyAttack { charge_ms } => {
                                g.queued.push(Intent::HeavyAttack {
                                    ability: basic,
                                    aim: attack_aim,
                                    charge_ms,
                                    full: true,
                                });
                            }
                            play::attack::AttackEvent::HeavyChargeCancelled => {
                                g.queued.push(Intent::HeavyChargeCancel);
                            }
                            play::attack::AttackEvent::HeavyChargeStart => {}
                        }
                    }
                }
                g.repeat.release();
            }
            Action::Block => {
                let ranged = camera && ranged_basic(g);
                g.queued.push(if ranged {
                    Intent::Aim(false)
                } else {
                    Intent::Block(false)
                });
                // The attack that waited for the block to end starts now.
                if camera
                    && !ranged
                    && g.world.rules.block
                    && !wheel_open
                    && !g.rig.cursor_free
                    && f.held.contains(&Action::Attack)
                {
                    begin_attack(g);
                }
            }
            Action::Sprint if g.world.rules.sprint => g.queued.push(Intent::Sprint(false)),
            Action::AbilityWheel => {
                if wheel_allowed(g) {
                    g.ability_wheel.release();
                } else if g.ability_wheel.open {
                    g.ability_wheel.cancel();
                }
            }
            Action::Rotation if eso_dual_bar => {
                if let Some((5, ability)) = g.action_ground_held
                    && g.ground_aim == Some(ability)
                    && let Some(pt) = g.ground_point
                {
                    g.action_ground_held = None;
                    g.ground_aim = None;
                    g.ground_point = None;
                    g.queued.push(Intent::Use {
                        ability,
                        aim: ground_aim_at(pt),
                    });
                }
            }
            Action::Slot { bar: 0, slot } => {
                let back = play::bar::SLOTS_PER_BAR as u8;
                if quick_keys_use_wheel(g) {
                    // The press can have been the one of both bumpers.
                    let six = (eso_dual_bar && matches!(slot, 3 | 4)).then_some(5);
                    for place in [Some(quick_key_place(0, slot)), six].into_iter().flatten() {
                        let on_bar = place_on_bar(g, place, eso_dual_bar);
                        g.bar_keys.extend(on_bar.map(|n| (n, false)));
                    }
                } else {
                    g.bar_keys.push((slot + 1, false));
                }
                if eso_dual_bar && slot < back && !quick_keys_use_wheel(g) {
                    // The press can have been on the back bar, and the one of
                    // both bumpers was slot 6.
                    g.bar_keys.push((back + slot + 1, false));
                    if matches!(slot, 3 | 4) {
                        g.bar_keys.extend([(6, false), (back + 6, false)]);
                    }
                }
                if let Some((held_slot, ability)) = g.action_ground_held
                    && held_slot == slot
                    && g.ground_aim == Some(ability)
                    && let Some(pt) = g.ground_point
                {
                    g.action_ground_held = None;
                    g.ground_aim = None;
                    g.ground_point = None;
                    g.queued.push(Intent::Use {
                        ability,
                        aim: ground_aim_at(pt),
                    });
                }
            }
            _ => {}
        }
    }
    if g.rig.mode == Mode::Action {
        // An open menu frees the cursor too, so it can be clicked.
        let was_free = g.rig.cursor_free;
        g.rig.cursor_free = f.held.contains(&Action::ShowCursor)
            || g.rig.cursor_released
            || g.menu.open
            || g.flash_prefs_open
            || g.flash_window_open;
        if g.rig.cursor_free && !was_free {
            // The mouse is the interface's now. A ranged character whose aim
            // key stays held aims again once the cursor is locked.
            for button in 0..=2 {
                g.mapper.release(Source::Mouse(button));
            }
            let_go(g);
        }
    }
    // The ability wheel has the mouse and the right stick while it is open,
    // and on the frame it closes.
    if !wheel_open && !g.wheel_is_up() {
        let from_pad = f.last_device == Device::Gamepad;
        g.rig.look(f.look.0, f.look.1, g.orbit, from_pad);
    }
}

/// Turns this frame's movement input into the player's movement, facing and
/// camera yaw. A gamepad stick moves relative to the camera, and the body
/// turns to where it goes. The keys in the classic camera steer the way
/// SWTOR's do (`play::steer`). In the action camera the body faces the
/// camera, so a move toward the camera is a backpedal at its slower pace.
pub fn steer(g: &mut Game, f: &Frame, dt: f32) {
    use play::steer::{Rates, local_move, steer as steer_keys};
    // Autoplay moves and turns the player itself, in the sim step.
    if g.menu.gameplay.autoplay && g.talk.is_none() {
        return;
    }
    let tuned = viewer::tune::Movement::current();
    // The camera eases to the distance the wheel asked for.
    let k = if tuned.camera_zoom_rate > 0.0 {
        1.0 - (-tuned.camera_zoom_rate * dt).exp()
    } else {
        1.0
    };
    // The aim zoom shortens the distance on top of that ([`ease_aim_zoom`]).
    let scale = g.aim_zoom.applied.unwrap_or(1.0);
    let unzoomed = g.rig.distance / scale;
    g.rig.distance = (unzoomed + (g.zoom_target - unzoomed) * k) * scale;
    let rates = Rates {
        turn: tuned.keyboard_turn_degrees.to_radians(),
        backpedal: tuned.backpedal_share,
        // While a mouse button turns the camera, or when Smart Camera is off,
        // the camera stays where the player put it.
        follow: if g.orbit || !g.menu.gameplay.smart_camera || tuned.smart_camera <= 0.5 {
            0.0
        } else {
            tuned.camera_follow_rate
        },
    };
    g.steered = false;
    g.turn_rate = 0.0;
    let from_pad = f.last_device == Device::Gamepad && f.movement != (0.0, 0.0);
    if g.rig.mode == Mode::Classic && !from_pad {
        let mut keys = g.steer_keys;
        // Both mouse buttons or autorun move forward.
        if (g.mouse_run || g.autorun) && keys.forward == 0.0 {
            keys.forward = 1.0;
        }
        // In first person the character faces where the player looks.
        let facing = if g.rig.in_head() { g.rig.yaw } else { g.facing };
        let s = steer_keys(keys, g.mouse_steer, facing, g.rig.yaw, rates, dt);
        g.facing = s.facing;
        g.rig.yaw = s.camera_yaw;
        g.movement = s.movement;
        g.turn_rate = s.turn_rate;
        g.steered = true;
        static STEER_LOG: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if *STEER_LOG.get_or_init(|| std::env::var("OPENHERO_STEER_LOG").is_ok_and(|v| v == "1")) {
            let at = g.world.unit(PLAYER).map(|u| u.position);
            info!(
                "steer: facing {:.2} camera {:.2} movement ({:.2}, {:.2}) turn {:.2} at {at:?}",
                g.facing, g.rig.yaw, g.movement.0, g.movement.1, g.turn_rate
            );
        }
    } else if g.rig.mode == Mode::Action {
        let (x, y) = local_move(f.movement.0, f.movement.1, rates.backpedal);
        g.movement = camera_relative(x, y, g.rig.yaw);
    } else {
        g.movement = camera_relative(f.movement.0, f.movement.1, g.rig.yaw);
    }
}

/// Zooms in while a ranged character aims in the action camera, and out again
/// after. The distance the player chose (`g.zoom_target`) stays as it is. The
/// field of view does most of the zoom ([`sync`] sets it), and the crosshair
/// stays on the same place all the while.
fn ease_aim_zoom(g: &mut Game, walk: &Walk, dt: f32) {
    let feel = g.weapon_feel.values();
    let aiming = action_camera(g)
        && g.talk.is_none()
        && g.world.unit(PLAYER).is_some_and(|u| u.aiming && u.alive());
    let unzoomed = g.rig.distance / g.aim_zoom.applied.unwrap_or(1.0);
    let before = g.aim_zoom.amount;
    g.aim_zoom.step(aiming, dt);
    let scale = g.aim_zoom.boom_scale(&feel, unzoomed);
    g.aim_zoom.applied = Some(scale);
    g.rig.distance = unzoomed * scale;

    let own = g.rig.shoulder - g.aim_zoom.side;
    let side = if action_camera(g) {
        g.aim_zoom.side_for(g.rig.shoulder_offset, own)
    } else if before > 0.0 {
        // The player left the action camera, so the rest only fades.
        g.aim_zoom.side * (g.aim_zoom.amount / before).min(1.0)
    } else {
        0.0
    };
    if side != g.aim_zoom.side {
        g.aim_zoom.side = side;
        slide_camera(g, walk, own + side);
    }
}

// Any closer, [`camera_view`] would draw the camera in behind the character, and
// the crosshair would leave what it was on.
const _: () = assert!(play::camera::AIM_BOOM_MIN >= SHOULDER_COMPRESS_START);

/// Moves the camera sideways to `to` metres. In the action camera it turns as
/// far as the place under the crosshair needs to stay there, so the shots still
/// go to that place.
fn slide_camera(g: &mut Game, walk: &Walk, to: f32) {
    let Some(seen) = g.crosshair.filter(|_| action_camera(g)) else {
        g.rig.shoulder = to;
        return;
    };
    let feet = walk.feet(&g.world).unwrap_or(Vec3::ZERO);
    let focus = feet + Vec3::Y * (play::camera::EYE_HEIGHT + g.rig.vertical_offset);
    let forward = dir_to_bevy(g.rig.forward());
    let (eye, _, head) = camera_view(&g.rig, feet, &walk.collision);
    let boom = if head {
        0.0
    } else {
        (focus - eye).dot(forward)
    };
    let share = compressed_shoulder(1.0, boom, SHOULDER_COMPRESS_START, SHOULDER_COMPRESS_END);
    let ahead = (seen.point - focus).dot(forward);
    g.rig.slide_shoulder(to, share, ahead);
}

/// The most that shots open the crosshair (`Game::reticle_bloom`).
const BLOOM_MAX: f32 = 1.5;

/// The abilities the player let off in the sim step just made: an instant
/// one as it was used, a cast as it filled, and a channel at each of its
/// ticks. `before` is what the player was casting before the step.
fn player_shots(w: &World, before: Option<swtor_prep::combat::Activating>) -> Vec<AbilityId> {
    use swtor_prep::combat::Activation;
    let after = w.unit(PLAYER).and_then(|u| u.caster.activating);
    let id_of = |index: u32| w.abilities.get(index as usize).map(|d| d.id);
    let mut shots: Vec<AbilityId> = w
        .events
        .iter()
        .filter_map(|e| match e {
            Event::Used { by, ability, .. } | Event::Shot { by, ability, .. }
                if *by == PLAYER =>
            {
                Some(*ability)
            }
            _ => None,
        })
        // A cast or a channel that only began has not gone off yet.
        .filter(|ability| after.is_none_or(|a| id_of(a.ability) != Some(*ability)))
        .collect();
    let same = |a: &swtor_prep::combat::Activating, b: &swtor_prep::combat::Activating| {
        a.ability == b.ability && a.started == b.started
    };
    // A channel under way ticked since the last step.
    if let Some(a) = after {
        let fired = before.filter(|b| same(b, &a)).map_or(0, |b| b.fired);
        if a.fired > fired {
            shots.extend(id_of(a.ability));
        }
    }
    // What was under way is over, and nothing broke it.
    if let Some(b) = before
        && after.is_none_or(|a| !same(&a, &b))
        && let Some(id) = id_of(b.ability)
    {
        let broken = w.events.iter().any(|e| {
            matches!(e, Event::CastBroken { by, ability } if *by == PLAYER && *ability == id)
                || matches!(e, Event::Interrupted { who, ability, .. } if *who == PLAYER && *ability == id)
        });
        let last = match b.activation {
            Activation::Cast { .. } => true,
            Activation::Channel { ticks, .. } => b.fired < ticks,
        };
        if last && !broken {
            shots.push(id);
        }
    }
    shots
}

/// Shows the kick of the player's own shots: the camera jumps up a little
/// and settles, and the crosshair opens. Only the drawn camera moves
/// ([`sync`]). The rig, which every shot is aimed by, does not.
fn show_recoil(g: &mut Game, shots: &[AbilityId]) {
    if !action_camera(g) {
        return;
    }
    let feel = g.weapon_feel.values();
    let caster = g.weapon_feel == play::weapon_feel::WeaponFeel::Caster;
    let fired = shots
        .iter()
        .filter_map(|id| g.world.ability(*id))
        .filter(|d| {
            let strikes = d.damage > 0 || !d.follow_ups.is_empty() || !d.off_hand.is_empty();
            // A thrown grenade does not kick the gun.
            let weapon = caster || d.attack == sim::resolve::Attack::Ranged;
            strikes && weapon && d.range > sim::MELEE_REACH
        })
        .count();
    if fired == 0 {
        return;
    }
    g.reticle_bloom = (g.reticle_bloom + feel.bloom_per_shot * fired as f32).min(BLOOM_MAX);
    if feel.recoil_kick_deg > g.action_camera_shake {
        g.action_camera_shake = feel.recoil_kick_deg;
        g.action_camera_shake_phase = 0.0;
    }
}

/// Updates the player's signed locomotion bearing (`g.loco_bearing`) and
/// drawn body yaw (`g.body_yaw = g.facing + g.loco_bearing`).
///
/// In Classic mode with `strafe_body_turn > 0.5`, the lower body turns up to
/// `±95°` toward the movement direction (or `wrap(rel + π)` when backpedaling)
/// just as SWTOR's `BearingDegrees` does. In the Action camera or with
/// `strafe_body_turn <= 0.5`, the bearing is clamped to `±aim_limit_degrees`
/// so the legs angle cleanly while the distributed spine counter-twist keeps
/// the chest and weapon facing forward.
///
/// Ramping `loco_bearing` as a signed scalar at `body_turn_rate` deg/s (with
/// a `1°` snap threshold) ensures `Q` ↔ `E` reversals sweep smoothly through
/// `0°` (the front) without ever flipping backward.
pub fn update_body_yaw(g: &mut Game, dt: f32) {
    use std::f32::consts::{PI, TAU};
    let wrap = |a: f32| (a + PI).rem_euclid(TAU) - PI;
    let tuned = viewer::tune::Movement::current();
    let target_bearing = if g.talk.is_some() || g.movement == (0.0, 0.0) {
        0.0
    } else {
        let way = g.movement.0.atan2(g.movement.1);
        let rel = wrap(way - g.facing);
        let is_fwd = !play::steer::bearing_is_backpedal(rel.to_degrees());
        let raw_bearing = if is_fwd { rel } else { wrap(rel + PI) };
        // In the first person view a body that turned all the way would have its
        // shoulder in front of the camera.
        let full_turn =
            g.rig.mode == Mode::Classic && tuned.strafe_body_turn > 0.5 && !g.rig.in_head();
        if full_turn {
            raw_bearing
        } else {
            let limit = viewer::tune::Animation::current()
                .aim_limit_degrees
                .to_radians();
            raw_bearing.clamp(-limit, limit)
        }
    };
    let rate_rad = tuned.body_turn_rate.to_radians();
    let delta = target_bearing - g.loco_bearing;
    if rate_rad <= 0.0 || delta.abs() <= 1.0_f32.to_radians() {
        g.loco_bearing = target_bearing;
    } else {
        g.loco_bearing += delta.signum() * (rate_rad * dt).min(delta.abs());
    }
    g.body_yaw = (g.facing + g.loco_bearing).rem_euclid(TAU);
}

/// When the player is next free to use an ability on the GCD: the end of
/// the global cooldown or of a cast, whichever is later.
pub fn busy_until(w: &World) -> u64 {
    w.unit(PLAYER).map_or(0, |u| {
        u.gcd_until.max(u.caster.activating.map_or(0, |a| a.ends))
    })
}

/// When the player is next free to use `p`. An ability off the global
/// cooldown waits only for a cast or channel to end; the rest wait for the
/// global cooldown too.
pub fn busy_until_for(w: &World, p: Press) -> u64 {
    match p {
        Press::Ability(id) if w.ability(id).is_some_and(|d| !d.on_gcd) => w
            .unit(PLAYER)
            .map_or(0, |u| u.caster.activating.map_or(0, |a| a.ends)),
        _ => busy_until(w),
    }
}

/// A press, through the ability queue. An ability is used now if the
/// player is free for it, or held if what keeps them busy is about to end:
/// the global cooldown or a cast for an ability on it, a cast alone for an
/// ability off it (an interrupt pressed as a cast finishes). A ground
/// ability goes straight to its reticle.
pub fn press(g: &mut Game, p: Press) {
    if g.style == viewer::options::CombatStyle::Tactical {
        crate::tactical::press(g, p);
        return;
    }
    if let Press::Ability(id) = p
        && g.world.ability(id).is_some_and(is_ground_ability)
    {
        fire(g, p);
        return;
    }
    let (now, busy) = (g.world.now, busy_until_for(&g.world, p));
    // An ability off the global cooldown used while free leaves a press
    // held for the global cooldown where it is.
    let off_gcd = matches!(p, Press::Ability(id) if g.world.ability(id).is_some_and(|d| !d.on_gcd));
    if off_gcd && busy <= now {
        fire(g, p);
        return;
    }
    if let Some(p) = g.queue.press(p, now, busy) {
        fire(g, p);
    }
}

/// SWTOR Auto-Target Closest Enemy: when activating an offensive ability with
/// no living hostile target selected, pick the nearest hostile enemy within
/// targeting range (at least 40 m) and clear any friendly NPC selection.
/// In the action camera the player's own aim picks the target, so it does
/// nothing there.
fn auto_target_for_attack(g: &mut Game, ability: AbilityId) -> Option<EntityId> {
    if action_camera(g) {
        return None;
    }
    let tuned = viewer::tune::Movement::current();
    if !(g.menu.gameplay.auto_target_closest && tuned.auto_target_closest > 0.5) {
        return None;
    }
    let def = g.world.ability(ability)?;
    if def.range <= 0 || def.heal.is_some() {
        return None;
    }
    let has_hostile = g
        .world
        .unit(PLAYER)
        .and_then(|u| u.target)
        .and_then(|t| g.world.unit(t))
        .is_some_and(|t| t.alive() && t.hostile);
    if has_hostile {
        return None;
    }
    let me = g
        .world
        .unit(PLAYER)
        .map_or([0.0; 3], |u| u.position.map(|v| v as f32));
    let near = candidates_within(&g.world, def.range.max(TARGET_REACH_CM));
    let t = targeting::nearest_hostile(me, g.rig.forward(), &near, f32::INFINITY)?;
    g.picked_npc = None;
    g.soft.current = Some(t);
    Some(t)
}

/// Whether an ability is aimed at the ground rather than a unit.
pub fn is_ground_ability(def: &sim::AbilityDef) -> bool {
    matches!(
        def.target_rule,
        sim::TargetRule::GroundAoE | sim::TargetRule::PersistentGround
    ) || matches!(def.aoe, sim::AoE::GroundCircle { .. })
}

/// The ground point a click at `pt` (Bevy world metres) aims at.
fn ground_aim_at(pt: [f32; 3]) -> Aim {
    let sim = viewer::from_bevy(Vec3::from(pt));
    Aim::Ground([sim[0] / 100.0, sim[1] / 100.0, sim[2] / 100.0])
}

/// The point in front of the player the reticle starts on.
fn default_ground_point(g: &Game) -> Option<[f32; 3]> {
    let p = g.world.unit(PLAYER).map(|u| viewer::to_bevy(u.position))?;
    let dist = if g.rig.pitch < -0.08 {
        (2.4 / (-g.rig.pitch).tan()).clamp(3.0, 22.0)
    } else {
        10.0
    };
    let dir = Vec3::new(-g.rig.yaw.sin(), 0.0, -g.rig.yaw.cos());
    let pt = p + dir * dist;
    Some([pt.x, p.y, pt.z])
}

/// How near and how far from the player's centre the ground that `def` is put
/// on may be, in metres. The sim measures the range from the edge of the
/// player's body ([`sim::Unit::reaches_point`]). `open` is the farthest range,
/// in metres, for an ability that names none.
fn ground_reach_m(w: &World, def: Option<&sim::AbilityDef>, open: f32) -> (f32, f32) {
    let body = w.unit(PLAYER).map_or(0, |me| me.body_radius.max(0)) as f32 / 100.0;
    let of = |cm: i32| (cm > 0).then_some(cm as f32 / 100.0 + body);
    let near = def.and_then(|d| of(d.min_range)).unwrap_or(0.0);
    let far = def
        .and_then(|d| of(w.reach_of(PLAYER, d)))
        .unwrap_or(open + body);
    (near, far.max(near))
}

/// Clamps a world ground point (Bevy metres) horizontally to `ability`'s
/// `[min_range, max_range]` relative to the player's current position.
fn clamp_ground_point_to_ability(g: &Game, ability: AbilityId, mut pt: [f32; 3]) -> [f32; 3] {
    let Some(me) = g.world.unit(PLAYER) else {
        return pt;
    };
    let feet = viewer::to_bevy(me.position);
    let (min_m, max_m) = ground_reach_m(&g.world, g.world.ability(ability), 30.0);
    let dx = pt[0] - feet.x;
    let dz = pt[2] - feet.z;
    let dist = (dx * dx + dz * dz).sqrt();
    if dist > max_m && dist > 1e-4 {
        let scale = max_m / dist;
        pt[0] = feet.x + dx * scale;
        pt[2] = feet.z + dz * scale;
    } else if min_m > 0.0 && dist < min_m {
        if dist > 1e-4 {
            let scale = min_m / dist;
            pt[0] = feet.x + dx * scale;
            pt[2] = feet.z + dz * scale;
        } else {
            let (s, c) = g.rig.yaw.sin_cos();
            pt[0] = feet.x + s * min_m;
            pt[2] = feet.z - c * min_m;
        }
    }
    pt
}

/// The spot under the current target, for a harmful ground ability in the
/// action camera with `action_ground_on_target` on. `None` when there is no
/// enemy to put it on or the enemy is out of reach: the player then places it.
fn ground_on_target(g: &Game, ability: AbilityId) -> Option<Aim> {
    if !action_camera(g) || !g.menu.gameplay.action_ground_on_target {
        return None;
    }
    if g.world.ability(ability)?.heal.is_some() {
        return None;
    }
    let target = g.soft.current.and_then(|t| g.world.unit(t))?;
    if !target.hostile || !target.alive() {
        return None;
    }
    let aim = ground_aim_at(viewer::to_bevy(target.position).to_array());
    let reached = !matches!(
        g.world.check_aim(PLAYER, ability, aim),
        Err(Refusal::OutOfRange | Refusal::TooClose)
    );
    reached.then_some(aim)
}

pub fn fire(g: &mut Game, p: Press) {
    let ability = match p {
        Press::Ability(a) => Some(a),
        Press::Rotation => next_in_rotation(g),
        Press::Item(_) => None,
    };
    let Some(ability) = ability else { return };
    let ground = g.world.ability(ability).is_some_and(is_ground_ability);
    if ground {
        let now = g.world.now;
        // The option to put ground abilities on the current target. It goes
        // before every way of placing them by hand.
        if let Some(aim) = ground_on_target(g, ability) {
            g.ground_aim = None;
            g.ground_point = None;
            g.action_ground_held = None;
            g.queued.push(Intent::Use { ability, aim });
            return;
        }
        // Action Mode QuickCastGround:
        // - On: instant cast at the reticle's ground point, clamped to [min_range, max_range].
        // - Automatic: arm on press, cast immediately on key release (handled in `act`).
        // - Off: classic two-step placement.
        if g.rig.mode == Mode::Action
            && g.menu.gameplay.quick_cast_ground == input::options::QuickCastGround::On
        {
            let raw_pt = g
                .ground_point
                .or_else(|| default_ground_point(g))
                .unwrap_or([0.0; 3]);
            let pt = clamp_ground_point_to_ability(g, ability, raw_pt);
            g.ground_aim = None;
            g.ground_point = None;
            g.queued.push(Intent::Use {
                ability,
                aim: ground_aim_at(pt),
            });
            return;
        }
        // The clock stands still in a tactical pause, so there every second
        // press would look like a quick one.
        let double = !g.tactical.paused
            && g.ground_last_press
                .is_some_and(|(a, t)| a == ability && now.saturating_sub(t) <= 450);
        g.ground_last_press = Some((ability, now));
        if double
            && let Some(t) = g
                .soft
                .current
                .or_else(|| g.world.unit(PLAYER).and_then(|u| u.target))
            && let Some(tu) = g.world.unit(t)
        {
            let p = viewer::to_bevy(tu.position);
            g.ground_aim = None;
            g.ground_point = None;
            g.queued.push(Intent::Use {
                ability,
                aim: ground_aim_at([p.x, p.y, p.z]),
            });
            return;
        }
        if g.ground_aim == Some(ability)
            && let Some(pt) = g.ground_point
        {
            g.ground_aim = None;
            g.ground_point = None;
            g.queued.push(Intent::Use {
                ability,
                aim: ground_aim_at(pt),
            });
            return;
        }
        g.ground_aim = Some(ability);
        if g.ground_point.is_none() {
            g.ground_point = default_ground_point(g);
        }
        return;
    }
    if g.ground_aim.take().is_some() {
        g.ground_point = None;
    }
    if let Some(t) = auto_target_for_attack(g, ability) {
        g.queued.push(Intent::SetTarget(Some(t)));
    }
    let aim = aim_for(g, ability);
    // Automatic soft-aim assist in Action Mode: smoothly orient the character
    // toward the target without jerking camera yaw.
    if g.rig.mode == Mode::Action
        && let Some(tid) = faced_by(g, ability, aim)
        && let (Some(me), Some(tu)) = (g.world.unit(PLAYER), g.world.unit(tid))
    {
        let to = |p: [i32; 3]| p.map(|v| v as f32);
        g.action_soft_aim_yaw = Some(targeting::face_yaw(to(me.position), to(tu.position)));
    }
    if matches!(aim, Aim::Facing(_)) && attacks_freely(g, ability) {
        // The character faces the crosshair, not the target of an older
        // attack.
        g.action_soft_aim_yaw = None;
        g.action_weapon_drawn = true;
    }
    g.queued.push(Intent::Use { ability, aim });
}

/// The unit the player turns to when they use `ability` with `aim`. A heal
/// that goes to its caster turns them to nobody, also with an enemy targeted.
fn faced_by(g: &Game, ability: AbilityId, aim: Aim) -> Option<EntityId> {
    let asked = match aim {
        Aim::Target(t) => Some(t),
        _ => None,
    };
    let heals = g.world.ability(ability).is_some_and(|d| d.heal.is_some());
    let target = if heals {
        Some(g.world.heal_recipient(PLAYER, ability, asked))
    } else {
        asked
    };
    target.filter(|t| *t != PLAYER)
}

/// Follows the mouse or center-screen reticle with the ground reticle while a
/// ground ability is armed (or tracks the live reticle floor point when
/// `QuickCastGround::On` is active in Action Mode), confirming on left click
/// and cancelling on right click or Escape.
#[allow(clippy::too_many_arguments)]
pub fn ground_aim(
    mut game: ResMut<Game>,
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    walk: Res<Walk>,
    windows: Query<&Window, With<PrimaryWindow>>,
    camera: Query<(&Camera, &GlobalTransform), With<MainCamera>>,
) {
    let g = &mut *game;
    let instant_track = g.rig.mode == Mode::Action
        && !g.rig.cursor_free
        && g.menu.gameplay.quick_cast_ground == input::options::QuickCastGround::On;
    let armed_ability = g.ground_aim;
    if armed_ability.is_none() && !instant_track {
        return;
    }
    // The ability wheel has the mouse.
    if g.wheel_is_up() {
        return;
    }
    if g.talk.is_some() || g.menu.open || g.flash_prefs_open || g.creating {
        g.ground_aim = None;
        g.ground_point = None;
        g.action_ground_held = None;
        return;
    }
    if armed_ability.is_some()
        && (keys.just_pressed(KeyCode::Escape)
            || (mouse.just_pressed(MouseButton::Right) && !g.hud_pointer))
    {
        g.ground_aim = None;
        g.ground_point = None;
        g.action_ground_held = None;
        return;
    }
    if let Some(ability) = armed_ability
        && mouse.just_pressed(MouseButton::Left)
        && !g.hud_pointer
    {
        if let Some(pt) = g.ground_point {
            g.ground_aim = None;
            g.ground_point = None;
            g.action_ground_held = None;
            g.queued.push(Intent::Use {
                ability,
                aim: ground_aim_at(pt),
            });
        }
        return;
    }
    let (Ok(window), Ok((camera, at))) = (windows.single(), camera.single()) else {
        return;
    };
    let scripted = SCRIPT_POINTER
        .lock()
        .ok()
        .and_then(|p| *p)
        .map(|f| f * Vec2::new(window.width(), window.height()));
    let feet = walk.feet(&g.world).unwrap_or(Vec3::ZERO);
    let (origin, dir) = if scripted.is_none() && !g.rig.cursor_free && g.rig.mode == Mode::Action {
        // The crosshair, without the recoil that the drawn camera shows.
        crosshair_ray(g, &walk)
    } else {
        let Some(cursor) = scripted.or_else(|| window.cursor_position()) else {
            return;
        };
        let Ok(ray) = camera.viewport_to_world(at, cursor) else {
            return;
        };
        (ray.origin, Vec3::from(ray.direction))
    };
    // When tracking live reticle floor for `QuickCastGround::On` (no armed
    // ability), keep the floor point unclamped up to 35 m so `fire()` clamps
    // to the actual ground ability's `[min_range, max_range]`.
    let armed = armed_ability.and_then(|ab| g.world.ability(ab));
    let (min_m, max_m) = ground_reach_m(&g.world, armed, 35.0);
    // Intersect the floor plane when looking downward; if aiming at the sky or
    // past max_range, project along the horizontal look ray at max_range and
    // snap to the nearest walkable floor height via `walk.collision.floor_y_near`.
    let mut hit = if dir.y < -1e-4 {
        let t = (feet.y - origin.y) / dir.y;
        if t > 0.0 {
            origin + dir * t
        } else {
            let horiz = Vec3::new(dir.x, 0.0, dir.z).normalize_or_zero();
            feet + horiz * max_m
        }
    } else {
        let horiz = Vec3::new(dir.x, 0.0, dir.z).normalize_or_zero();
        feet + horiz * max_m
    };
    let horiz_delta = Vec3::new(hit.x - feet.x, 0.0, hit.z - feet.z);
    let dist = horiz_delta.length();
    if dist > max_m && dist > 1e-4 {
        let clamped = horiz_delta * (max_m / dist);
        hit.x = feet.x + clamped.x;
        hit.z = feet.z + clamped.z;
    } else if min_m > 0.0 && dist < min_m && dist > 1e-4 {
        let clamped = horiz_delta * (min_m / dist);
        hit.x = feet.x + clamped.x;
        hit.z = feet.z + clamped.z;
    }
    if let Some(fy) = walk.collision.floor_y_near(bevy_to_area(hit), 6.0) {
        hit.y = fy;
    }
    g.ground_point = Some([hit.x, hit.y, hit.z]);
}

/// Whether an attack with `ability` may go along the crosshair and strike
/// nothing. The free aim rule allows that in the action camera for abilities
/// that do damage at a distance or in melee. It does not allow it for leaps
/// and pulls, which need someone to go to or to fetch.
fn attacks_freely(g: &Game, ability: AbilityId) -> bool {
    action_camera(g)
        && g.world.rules.free_aim
        && g.world.ability(ability).is_some_and(|d| {
            harms(&g.world, d) && d.range > 0 && !d.leap && !d.pull && !is_ground_ability(d)
        })
}

/// Whether an ability is a ranged weapon attack, whose blows are numbered.
fn ranged_attack(w: &World, ability: AbilityId) -> bool {
    w.ability(ability)
        .is_some_and(|d| d.attack == sim::resolve::Attack::Ranged && d.heal.is_none())
}

/// Whether the clash of this event waits until the weapons meet, which is a
/// blocked melee blow.
fn clashes_later(w: &World, e: &Event) -> bool {
    matches!(*e, Event::Blocked { ability, .. } if w.rules.block && !ranged_attack(w, ability))
}

/// Plays the clash and the sparks of each blocked melee blow as the weapons meet.
pub fn show_block_contacts(
    game: Option<ResMut<Game>>,
    mut sounds: ResMut<driven::CombatSoundQueue>,
    mut sparks: ResMut<viewer_bodies::fx::ActionFxQueue>,
    mut asks: ResMut<driven::Asks>,
) {
    let contacts = driven::take_blades_met();
    if contacts.is_empty() {
        return;
    }
    let Some(mut game) = game else {
        return;
    };
    for contact in contacts {
        contact.answers(&mut asks);
        let Some(stands) = game.world.unit(contact.on).map(|u| to_bevy(u.position)) else {
            continue;
        };
        let pos = contact.at.unwrap_or(stands);
        let cue = if contact.perfect {
            openhero_state::ActionSoundCue::PerfectBlockChime
        } else {
            openhero_state::ActionSoundCue::BlockClash
        };
        crate::play_action_cue(cue, pos, &mut sounds);
        sparks
            .0
            .push(viewer_bodies::fx::ActionFxTrigger::BlockSparks {
                defender: contact.on,
                attacker: contact.by,
                perfect: contact.perfect,
                at: contact.at,
            });
        if contact.perfect && contact.on == PLAYER {
            let tuned = viewer::tune::ActionMode::current();
            game.action_hitstop_secs = tuned.hitstop_ms as f32 / 1000.0;
            game.action_camera_shake = tuned.hitstop_camera_kick_deg;
            game.action_camera_shake_phase = 0.0;
        }
    }
}

/// The combat result that the scripts see for a blocked blow. A lightsaber turns a
/// bolt aside (53), so the scripts send the bolt to the blade, off it again and ask
/// for the deflection. A shot that another weapon blocks counts as parried (31),
/// so its bolt leaves no hit on the body. Any other blocked blow counts as a plain
/// hit (1).
fn blocked_result(w: &World, on: EntityId, ability: AbilityId) -> i64 {
    if w.turns_bolt(on, ability) {
        sim::Avoided::Deflect.eff_result()
    } else if ranged_attack(w, ability) {
        sim::Avoided::Parry.eff_result()
    } else {
        1
    }
}

/// Whether the use of `ability` launches one projectile for all the targets it
/// has among `events`, as an area attack does. Their landings then stay together
/// and wait for that projectile.
fn one_shot_for_all(events: &[Event], ability: AbilityId) -> bool {
    if !viewer_bodies::fx::ability_launches_projectile(ability)
        || viewer_bodies::fx::ability_launches_on_landing(ability)
    {
        return false;
    }
    let mut struck = events.iter().filter_map(|e| match *e {
        Event::Hit {
            by, on, ability: a, ..
        }
        | Event::Blocked {
            by, on, ability: a, ..
        }
        | Event::Defended {
            by, on, ability: a, ..
        }
        | Event::Resisted {
            by, on, ability: a, ..
        }
        | Event::Avoided {
            by, on, ability: a, ..
        } if a == ability => Some((by, on)),
        _ => None,
    });
    let Some((by, on)) = struck.next() else {
        return false;
    };
    struck.any(|(b, o)| b == by && o != on)
}

/// The ranged abilities among this step's blows whose shots the player sees
/// fly. Their scripts launch the shots, or the attacker's gun draws plain bolts
/// for them.
fn bolts_drawn(events: &[Event], blows: &[Option<viewer_bodies::fx::Blow>]) -> Vec<AbilityId> {
    let mut drawn = Vec::new();
    for (e, _) in events.iter().zip(blows).filter(|(_, b)| b.is_some()) {
        let (by, ability) = match *e {
            Event::Hit { by, ability, .. }
            | Event::Blocked { by, ability, .. }
            | Event::Defended { by, ability, .. }
            | Event::Resisted { by, ability, .. }
            | Event::Avoided { by, ability, .. } => (by, ability),
            _ => continue,
        };
        // Slot 2 is the main hand's gun.
        let gun = || {
            driven::body_weapon_slots(by)
                .iter()
                .any(|(slot, _)| *slot == 2)
        };
        if !drawn.contains(&ability)
            && (viewer_bodies::fx::ability_shots_scripted(ability) || gun())
        {
            drawn.push(ability);
        }
    }
    drawn
}

/// Whether an ability hurts an enemy it strikes, at once or over time.
fn harms(w: &World, d: &sim::AbilityDef) -> bool {
    d.heal.is_none() && d.target_rule != sim::TargetRule::Friendly && w.does_damage(d)
}

/// Whether `def` can strike `t` from where the player stands, by the sim's
/// own reach. Cooldowns and costs do not count. `needs_sight` asks for a
/// clear line even when the ability does not.
fn can_strike(w: &World, def: &sim::AbilityDef, t: EntityId, needs_sight: bool) -> bool {
    let (Some(me), Some(u)) = (w.unit(PLAYER), w.unit(t)) else {
        return false;
    };
    if !u.alive() || !me.opposes(u) {
        return false;
    }
    if !me.reaches(u, w.reach_of(PLAYER, def)) || me.too_close(u, def.min_range) {
        return false;
    }
    if !needs_sight && !def.flags.requires_line_of_sight {
        return true;
    }
    !w.sight_to(me, u)
}

/// Where an ability goes. The classic camera: the current target. The
/// action camera: the locked target, or the one under the crosshair if it is
/// in the ability's reach, else the way the camera looks. The sim uses that
/// direction only with the free aim rule. With that rule an attack also goes
/// the way the camera looks when it cannot strike the locked target.
pub fn aim_for(g: &Game, ability: AbilityId) -> Aim {
    aim_with(g, ability, false)
}

/// Where a light or heavy attack goes. The sim asks for a clear line for
/// each of them, whatever the ability's record says.
fn swing_aim(g: &Game, ability: AbilityId) -> Aim {
    aim_with(g, ability, true)
}

fn aim_with(g: &Game, ability: AbilityId, needs_sight: bool) -> Aim {
    if g.rig.mode == Mode::Classic {
        return Aim::None;
    }
    let w = &g.world;
    if attacks_freely(g, ability)
        && let Some(def) = w.ability(ability)
    {
        return match g.soft.current {
            Some(t) if can_strike(w, def, t, needs_sight) => Aim::Target(t),
            _ => Aim::Facing(g.rig.forward()),
        };
    }
    let reach = w.ability(ability).map_or(0, |a| w.reach_of(PLAYER, a));
    let in_reach = |t: EntityId| {
        let (Some(me), Some(u)) = (w.unit(PLAYER), w.unit(t)) else {
            return false;
        };
        u.alive() && (reach <= 0 || me.reaches(u, reach))
    };
    match g.soft.current {
        Some(t) if g.soft.locked => Aim::Target(t),
        Some(t) if in_reach(t) => Aim::Target(t),
        _ => Aim::Facing(g.rig.forward()),
    }
}

pub fn candidates(w: &World) -> Vec<Candidate> {
    candidates_where(w, |_, _| true)
}

/// The bodies within `range` cm of the player, measured between the bodies'
/// edges.
fn candidates_within(w: &World, range: i32) -> Vec<Candidate> {
    candidates_where(w, |me, u| me.reaches(u, range))
}

/// The living bodies that `keep` takes. It gets the player and the body.
fn candidates_where(w: &World, keep: impl Fn(&sim::Unit, &sim::Unit) -> bool) -> Vec<Candidate> {
    let me = w.unit(PLAYER);
    w.units
        .iter()
        .filter(|u| u.alive() && me.is_none_or(|me| keep(me, u)))
        .map(|u| {
            let chest = [
                u.position[0],
                u.position[1],
                u.position[2].saturating_add(100),
            ];
            let visible = u.id == PLAYER || me.is_none_or(|me| !w.sight_to(me, u));
            Candidate {
                id: u.id,
                // The chest, not the feet: what the reticle is aimed at.
                position: [chest[0] as f32, chest[1] as f32, chest[2] as f32],
                hostile: u.hostile,
                visible,
            }
        })
        .collect()
}

/// Where the crosshair's ray starts and the way it goes, in Bevy's space.
fn crosshair_ray(g: &Game, walk: &Walk) -> (Vec3, Vec3) {
    ray_of(&g.rig, g, walk)
}

fn ray_of(rig: &play::camera::Rig, g: &Game, walk: &Walk) -> (Vec3, Vec3) {
    let feet = walk.feet(&g.world).unwrap_or(Vec3::ZERO);
    let (eye, look, _) = camera_view(rig, feet, &walk.collision);
    (eye, (look - eye).normalize_or_zero())
}

/// The place under the crosshair that a shot along `way` goes to. `way` is in
/// the sim's axes, with any length. The camera may have turned a little since
/// the shot was asked for, so the crosshair is put back to `way` first.
/// `reach` is how far from the character's feet it may lie, in metres.
fn shot_point(g: &Game, walk: &Walk, way: [f32; 3], reach: f32) -> FreeShot {
    let feet = walk.feet(&g.world).unwrap_or(Vec3::ZERO);
    let nowhere = FreeShot {
        point: feet,
        surface: false,
    };
    let way = Vec3::from(way).normalize_or_zero();
    if way == Vec3::ZERO {
        return nowhere;
    }
    let rig = play::camera::Rig {
        yaw: way.x.atan2(way.y),
        pitch: way.z.clamp(-1.0, 1.0).asin(),
        ..g.rig
    };
    let (eye, dir) = ray_of(&rig, g, walk);
    if dir == Vec3::ZERO {
        return nowhere;
    }
    let start = shot_start(walk, feet, eye, dir);
    // How far along the ray the ability's reach ends.
    let from_feet = start - feet;
    let half = from_feet.dot(dir);
    let inside = half * half - from_feet.length_squared() + reach * reach;
    let length = if inside > 0.0 {
        (inside.sqrt() - half).max(0.0)
    } else {
        0.0
    };
    let hit = surface_on_ray(walk, feet.y, start, dir, length);
    FreeShot {
        point: hit.unwrap_or(start + dir * length),
        surface: hit.is_some(),
    }
}

/// Where a shot along the crosshair starts to count: beside the character's
/// head. `eye` is the camera's place and `dir` the way it looks.
fn shot_start(walk: &Walk, feet: Vec3, eye: Vec3, dir: Vec3) -> Vec3 {
    // What stands between the camera and the character does not count, so the
    // ray starts beside the character's head. A wall between the head and
    // that place would be passed through, so there it starts at the head.
    let head = feet + Vec3::Y * play::camera::EYE_HEIGHT;
    let beside = eye + dir * (head - eye).dot(dir).max(0.0);
    if walk
        .collision
        .shot_hit(bevy_to_area(head), bevy_to_area(beside))
        .is_some()
    {
        head
    } else {
        beside
    }
}

/// The first wall, object or ground within `length` metres of `start` along
/// `dir`. `floor` is the height of the character's feet.
fn surface_on_ray(walk: &Walk, floor: f32, start: Vec3, dir: Vec3, length: f32) -> Option<Vec3> {
    let area = &walk.collision;
    if area.is_empty() {
        // The practice arena is a flat floor with no collision of its own.
        let down = (floor - start.y) / dir.y;
        return (dir.y < 0.0 && (0.0..=length).contains(&down)).then(|| start + dir * down);
    }
    // A piece at a time, so a long ray does not gather the whole area. The
    // pieces overlap a little, so that nothing slips through between two.
    const PIECE: f32 = 4.0;
    const OVERLAP: f32 = 0.01;
    let mut done = 0.0;
    while done < length {
        let end = (done + PIECE).min(length);
        let from = start + dir * (done - OVERLAP).max(0.0);
        let to = start + dir * end;
        if let Some(hit) = area.shot_hit(bevy_to_area(from), bevy_to_area(to)) {
            return Some(area_to_bevy(hit.point));
        }
        done = end;
    }
    None
}

/// The bodies that the crosshair can be on, with how each is animated.
type AimedBodies<'w, 's> = Query<
    'w,
    's,
    (
        &'static Body,
        &'static SkinnedBody,
        Option<&'static viewer_bodies::driven::Driven>,
    ),
>;

/// How thick a body is around its bones, in metres, for a body of the usual
/// size. OpenHero's own number.
const BONE_THICKNESS_M: f32 = 0.17;
/// How tall and how wide a body of the usual size is when nothing is drawn for
/// it, in metres.
const BODY_HEIGHT_M: f32 = 1.8;
const BODY_WIDTH_M: f32 = 0.35;

/// How far along a ray it comes within `radius` of the line from `a` to `b`.
/// `None` when it never does within `length`. `dir` is one metre long.
fn ray_meets(
    start: Vec3,
    dir: Vec3,
    length: f32,
    (a, b): (Vec3, Vec3),
    radius: f32,
) -> Option<f32> {
    let (line, from) = (b - a, start - a);
    let size = line.length_squared();
    let (slope, along, across) = (dir.dot(line), dir.dot(from), line.dot(from));
    // The nearest place on the ray first, then on the line, then on the ray
    // again, because each has two ends.
    let turn = size - slope * slope;
    let first = if turn > 1e-6 {
        ((slope * across - size * along) / turn).clamp(0.0, length)
    } else {
        0.0
    };
    let on_line = if size > 1e-8 {
        ((slope * first + across) / size).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let nearest = (slope * on_line - along).clamp(0.0, length);
    let off = (start + dir * nearest).distance_squared(a + line * on_line);
    let deep = radius * radius - off;
    (deep >= 0.0).then(|| (nearest - deep.sqrt()).max(0.0))
}

/// How far along a ray it meets a drawn body. The body counts as thick lines
/// between its joints, so the answer follows its pose. `size` is how much larger
/// than usual the body is.
fn ray_meets_bones(
    body: &SkinnedBody,
    joints: &Query<&GlobalTransform>,
    (start, dir, length): (Vec3, Vec3, f32),
    size: f32,
) -> Option<f32> {
    let bones = &body.set.skeleton.skeleton;
    // The first bone and the hips' own root stand on the ground, and the name
    // plate floats over the head.
    let counts = |i: usize| {
        i != 0
            && Some(i) != body.set.compiled.bip01
            && !bones
                .get(i)
                .is_some_and(|b| b.name.eq_ignore_ascii_case("nameplate"))
    };
    let place = |i: usize| Some(joints.get(body.joint(i)?).ok()?.translation());
    body.active_joints
        .iter()
        .filter(|(i, _)| counts(*i))
        .filter_map(|(i, joint)| {
            let at = joints.get(*joint).ok()?.translation();
            let parent = bones
                .get(*i)
                .and_then(|b| b.parent)
                .map(|p| p as usize)
                .filter(|p| counts(*p))
                .and_then(place)
                .unwrap_or(at);
            ray_meets(start, dir, length, (parent, at), BONE_THICKNESS_M * size)
        })
        .min_by(f32::total_cmp)
}

/// The nearest standing body on a ray, other than the player's, and how far along
/// the ray it is. The fight decides a killing shot before the shot leaves the
/// gun, so a body counts until it is seen to fall. An enemy that hides is left out, so the crosshair does not
/// give it away.
fn body_on_ray(
    g: &Game,
    walk: &Walk,
    bodies: &AimedBodies,
    joints: &Query<&GlobalTransform>,
    (start, dir, length): (Vec3, Vec3, f32),
) -> Option<(EntityId, f32)> {
    let me = g.world.unit(PLAYER);
    let mut nearest: Option<(EntityId, f32)> = None;
    for u in &g.world.units {
        let hides = u.stealthed && me.is_some_and(|me| me.opposes(u));
        if u.id == PLAYER || hides {
            continue;
        }
        let feet = match walk.foes.get(&u.id) {
            Some(foe) => area_to_bevy(foe.motion.feet),
            None => to_bevy(u.position),
        };
        let size = u.body_radius.max(0) as f32 / sim::DEFAULT_BODY_RADIUS_CM as f32;
        let size = size.clamp(0.5, 8.0);
        // A body far from the ray is passed over without a look at its bones.
        let around = 3.0 * size.max(1.0);
        let along = (feet - start).dot(dir).clamp(0.0, length);
        if feet.distance_squared(start + dir * along) > around * around {
            continue;
        }
        let length = nearest.map_or(length, |(_, at)| at);
        let drawn = bodies.iter().find(|(body, ..)| body.0 == u.id);
        let fell = match drawn.and_then(|(.., driven)| driven) {
            Some(driven) => driven.driver.dead(),
            None => !u.alive(),
        };
        if fell {
            continue;
        }
        let at = match drawn.filter(|(_, skinned, _)| !skinned.active_joints.is_empty()) {
            Some((_, skinned, _)) => ray_meets_bones(skinned, joints, (start, dir, length), size),
            None => {
                let wide = BODY_WIDTH_M * size;
                let top = (BODY_HEIGHT_M * size - wide).max(wide);
                let ends = (feet + Vec3::Y * wide, feet + Vec3::Y * top);
                ray_meets(start, dir, length, ends, wide)
            }
        };
        if let Some(at) = at {
            nearest = Some((u.id, at));
        }
    }
    nearest
}

/// What lies under the crosshair: the nearest of a surface and a living body, up
/// to the farthest that a projectile flies. It is `None` outside the Action
/// combat style and its camera.
fn under_crosshair(
    g: &Game,
    walk: &Walk,
    bodies: &AimedBodies,
    joints: &Query<&GlobalTransform>,
) -> Option<viewer::state::Crosshair> {
    if !action_camera(g) {
        return None;
    }
    let feet = walk.feet(&g.world).unwrap_or(Vec3::ZERO);
    let (eye, dir) = crosshair_ray(g, walk);
    if dir == Vec3::ZERO {
        return None;
    }
    let start = shot_start(walk, feet, eye, dir);
    let farthest = viewer_fx::projectile_oracle::FARTHEST;
    let body = body_on_ray(g, walk, bodies, joints, (start, dir, farthest));
    // Nothing behind the body matters.
    let length = body.map_or(farthest, |(_, at)| at);
    let wall = surface_on_ray(walk, feet.y, start, dir, length);
    Some(viewer::state::Crosshair {
        point: wall.unwrap_or(start + dir * length),
        way: dir,
        surface: wall.is_some(),
        body: body.filter(|_| wall.is_none()).map(|(id, _)| id),
    })
}

/// Sets [`Game::free_shot`] after a sim step. A cast or a channel keeps the
/// place it had when it started.
fn follow_free_shot(g: &mut Game, walk: &Walk) {
    let Some(way) = g.world.free_shot(PLAYER) else {
        g.free_shot = None;
        return;
    };
    let used = g.world.events.iter().rev().find_map(|e| match e {
        Event::Used { by, ability, .. } | Event::Shot { by, ability, .. } if *by == PLAYER => {
            Some(*ability)
        }
        _ => None,
    });
    let Some(def) = used.and_then(|a| g.world.ability(a)) else {
        return;
    };
    // Another ability leaves the attack before it as it was.
    if harms(&g.world, def) {
        // A cone in front of its user has its reach in the cone, and the sim
        // measures it from the user's centre. It measures any other range
        // from the edge of the user's body.
        let body = g.world.unit(PLAYER).map_or(0, |me| me.body_radius.max(0));
        let reach = match def.aoe {
            sim::AoE::Cone { range_cm, .. } if def.range == 0 => range_cm,
            _ => g.world.reach_of(PLAYER, def).saturating_add(body),
        };
        g.free_shot = Some(shot_point(
            g,
            walk,
            way.map(|v| v as f32),
            reach as f32 / 100.0,
        ));
    }
}

/// Who the heal of the `Event::Used` at `at` in the world's events goes to, or
/// the ground it was put on, in the simulation's centimetres. The effects of
/// its use play there. The unit's own target is often an enemy, whom a heal
/// never goes to. `aim` is how the player aimed it in this step. `None` when
/// the ability heals nobody.
fn heal_used_on(
    w: &World,
    at: usize,
    aim: Option<Aim>,
) -> Option<(Option<EntityId>, Option<[i32; 3]>)> {
    let Event::Used { by, ability, .. } = *w.events.get(at)? else {
        return None;
    };
    let def = w.ability(ability).filter(|d| d.heal.is_some())?;
    // A cast or a channel keeps its own target, whatever the player targets
    // next.
    if let Some(u) = w.unit(by)
        && let Some(act) = u.caster.activating
        && w.abilities
            .get(act.ability as usize)
            .is_some_and(|d| d.id == ability)
    {
        if let Some(t) = act.target {
            return Some((Some(EntityId(t)), None));
        }
        if u.cast_ground.is_some() {
            return Some((None, u.cast_ground));
        }
    }
    if let Some(Aim::Ground(place)) = aim {
        let cm = place.map(|v| (v * 100.0).round() as i32);
        return Some((None, Some(cm)));
    }
    // An instant heal has landed already. An area of healing lands on the unit
    // in its middle first. One that still flies has healed nobody, so what
    // this finds would be a tick of an older heal.
    let healed = w.events[at + 1..]
        .iter()
        .filter(|_| def.travel.is_none())
        .find_map(|e| match *e {
            Event::Healed {
                by: b,
                on,
                ability: a,
                ..
            } if b == by && a == ability => Some(on),
            _ => None,
        });
    let asked = match aim {
        Some(Aim::Target(t)) => Some(t),
        _ => None,
    };
    let on = healed.unwrap_or_else(|| w.heal_recipient(by, ability, asked));
    Some((Some(on), None))
}

/// Who an attack along the crosshair was drawn at: nobody when it has no
/// target, else the first unit it reached in this step. An attack that lands
/// later gives its target as `ahead`, the unit that stood in its way.
fn struck_along(w: &World, ability: AbilityId, ahead: Option<EntityId>) -> Option<EntityId> {
    if w.free_shot(PLAYER).is_some() {
        return None;
    }
    w.events
        .iter()
        .find_map(|e| match *e {
            Event::Hit {
                by, on, ability: a, ..
            }
            | Event::Blocked {
                by, on, ability: a, ..
            }
            | Event::Defended {
                by, on, ability: a, ..
            }
            | Event::Resisted {
                by, on, ability: a, ..
            } if by == PLAYER && a == ability => Some(on),
            _ => None,
        })
        .or(ahead)
}

/// How near the crosshair's ray passes to the head joint for a headshot, in
/// metres, on a body of the normal size.
const HEAD_RADIUS_M: f32 = 0.14;
/// How much larger that is on a gamepad.
const HEAD_RADIUS_PAD: f32 = 1.6;

/// Whether a ray from `eye` along the unit vector `dir` passes within
/// `radius` of `head`.
fn ray_near(eye: Vec3, dir: Vec3, head: Vec3, radius: f32) -> bool {
    let to = head - eye;
    let along = to.dot(dir);
    along > 0.0 && (to - dir * along).length() <= radius
}

/// Tells the sim whose head the crosshair is on, when that changed. The
/// intent goes before what was asked for this frame, so an attack made in the
/// same frame counts with it. `seen` is the sim's time and the number of
/// intents at the end of the last frame.
fn report_head_aim(g: &mut Game, head: Option<EntityId>, seen: &mut (u64, usize)) {
    let last = g
        .queued
        .iter()
        .rev()
        .find_map(|i| match i {
            Intent::HeadAim(t) => Some(*t),
            _ => None,
        })
        .unwrap_or_else(|| g.world.unit(PLAYER).and_then(|u| u.head_aim));
    if last != head {
        // The sim took the older intents if a step was made since.
        let at = if seen.0 == g.world.now {
            seen.1.min(g.queued.len())
        } else {
            0
        };
        g.queued.insert(at, Intent::HeadAim(head));
    }
}

/// The cover spot to mark for the player to roll to: the usable one nearest
/// to the crosshair. `eye` is the camera's place in the sim's axes, in
/// centimetres.
///
/// The second after taking cover, when no spot can be taken, does not hide
/// the mark.
fn marked_cover(g: &mut Game, eye: [f32; 3]) -> Option<usize> {
    let free_look = !g.rig.cursor_free && g.talk.is_none() && g.defeat.is_none() && !g.creating;
    if !free_look || g.world.cover_points.is_empty() {
        return None;
    }
    let i = g.world.units.iter().position(|u| u.id == PLAYER)?;
    let me = &mut g.world.units[i];
    if !me.can_take_cover {
        return None;
    }
    let (at, own) = (me.position, me.cover_point);
    // The sim's own test says no during the cooldown and the roll, so both
    // are put aside while it is asked.
    let ready_at = std::mem::replace(&mut me.cover_ready_at, 0);
    let rolling = if own.is_some() {
        me.leaping.take()
    } else {
        None
    };
    let mark = play::cover::pick_cover(
        eye,
        g.rig.forward(),
        g.world.cover_points_near(at, sim::COVER_ROLL_RANGE_CM),
        |spot| own != Some(spot) && g.world.can_reach_cover(PLAYER, spot),
        g.cover_mark,
    );
    let me = &mut g.world.units[i];
    me.cover_ready_at = ready_at;
    if rolling.is_some() {
        me.leaping = rolling;
    }
    mark
}

/// The action camera's reticle picks the target, every frame (2-stage capsule
/// raycast + magnetism cone with sticky decay). It also marks the cover spot
/// under the crosshair, and with the headshot rule on it tests the target's
/// head. In the Action combat style it notes what lies under the crosshair.
pub fn aim(
    mut game: ResMut<Game>,
    walk: Res<Walk>,
    (bodies, joints): (AimedBodies, Query<&GlobalTransform>),
    mut seen: Local<(u64, usize)>,
) {
    let g = &mut *game;
    g.crosshair = under_crosshair(g, &walk, &bodies, &joints);
    if g.rig.mode != Mode::Action {
        g.cover_mark = None;
        if g.world.rules.headshots {
            report_head_aim(g, None, &mut seen);
        }
        *seen = (g.world.now, g.queued.len());
        return;
    }
    let tuned = viewer::tune::ActionMode::current();
    g.soft.cone = g.weapon_feel.values().cone_with(tuned.magnetism_cone_rad);
    g.soft.grace_ms = tuned.soft_target_grace_ms as u64;
    g.soft.capsule_radius = (tuned.capsule_width * 0.5) * 100.0;
    g.soft.capsule_height = tuned.capsule_height * 100.0;
    let (eye, dir) = crosshair_ray(g, &walk);
    // The reach is measured from the character, as an ability's range is. The
    // bodies beyond it are left out here, so the search needs no limit.
    g.soft.range = f32::INFINITY;
    let before = g.soft.current;
    let now = g.soft.update_at(
        from_bevy(eye),
        g.rig.forward(),
        &candidates_within(&g.world, TARGET_REACH_CM),
        g.world.now,
    );
    if g.world.rules.headshots {
        let pad = g.frame.last_device == Device::Gamepad;
        let head = now.filter(|_| !g.rig.cursor_free).filter(|t| {
            // A body whose skeleton has no head has no weak point.
            let Some(at) = bodies
                .iter()
                .find(|(body, ..)| body.0 == *t)
                .and_then(|(_, skinned, _)| head_joint(skinned))
                .and_then(|joint| joints.get(joint).ok())
            else {
                return false;
            };
            let (scale, _, place) = at.to_scale_rotation_translation();
            let size = scale.abs().max_element() * if pad { HEAD_RADIUS_PAD } else { 1.0 };
            let point = |v: Vec3| fmt_swtor::math::V3::new(v.x, v.y, v.z);
            ray_near(eye, dir, place, HEAD_RADIUS_M * size)
                && !walk.collision.segment_blocked(point(eye), point(place))
        });
        report_head_aim(g, head, &mut seen);
    }
    if now != before {
        g.queued.push(Intent::SetTarget(now));
    }
    g.cover_mark = marked_cover(g, from_bevy(eye));
    *seen = (g.world.now, g.queued.len());
}

/// The Autoplay option's turn: the autopilot (`sim::autopilot`) picks the
/// player's target, walks the player into reach and uses the ability the
/// player's rotation suggests, through the same intents the keys make.
pub fn autoplay(g: &mut Game, locked: bool) {
    let suggested = g.rotation.next(&g.world.view(PLAYER));
    let plan = sim::autopilot::plan(&g.world, PLAYER, suggested, g.basic);
    let current = g.world.unit(PLAYER).and_then(|u| u.target);
    if plan.target != current {
        g.queued.push(Intent::SetTarget(plan.target));
    }
    g.movement = match plan.heading {
        Some(heading) if !locked => heading,
        _ => (0.0, 0.0),
    };
    if let (Some(me), Some(t)) = (
        g.world.unit(PLAYER),
        plan.target.and_then(|t| g.world.unit(t)),
    ) {
        let to = |p: [i32; 3]| p.map(|v| v as f32);
        g.facing = targeting::face_yaw(to(me.position), to(t.position));
        // The classic camera follows the body round.
        if g.rig.mode == Mode::Classic && !g.orbit {
            g.rig.yaw = g.facing;
        }
    }
    if let (Some(ability), Some(t)) = (plan.ability, plan.target) {
        g.queued.push(Intent::Use {
            ability,
            aim: Aim::Target(t),
        });
    }
}

/// How long a defeated practice-arena foe stays down before it comes back.
pub const PRACTICE_RESPAWN_MS: u64 = 5_000;

/// How long after its death a world mob encounter's foe comes back at its
/// post, when its records give no time we know: 6 minutes. The records mostly
/// name a timer whose length the game keeps on its servers, so this is our
/// choice.
pub const WORLD_MOB_RESPAWN_MS: u64 = 360_000;

pub use openhero_state::{CORPSE_FADE_MS, corpse_fade};

/// When a foe that died comes back, if ever: soon in the practice arena;
/// in an area only a world mob encounter's foe, after the time `authored` in
/// its records. A dynamic event's foe (or one without an encounter) stays
/// gone.
pub fn respawn_delay_ms(in_area: bool, world_mob: bool, authored: Option<u64>) -> Option<u64> {
    match (in_area, world_mob) {
        (false, _) => Some(PRACTICE_RESPAWN_MS),
        (true, true) => Some(authored.unwrap_or(WORLD_MOB_RESPAWN_MS)),
        (true, false) => None,
    }
}

/// Guard's hidden look records play by range: `/24/4` on the ward while its
/// guardian is within the record's 16 m, and `/24/6` on the guardian beyond
/// it. The ward aura's tick calls those records; here a change of range
/// ends the old look and cues the guardian's look scripts again at the new
/// distance, and the look ends when the ward aura comes off.
fn guard_looks(
    g: &Game,
    fx_cues: &mut viewer_bodies::fx::FxCues,
    look_stops: &mut viewer_bodies::fx::FxLookStops,
    seen: &mut std::collections::HashMap<
        (play::AbilityId, EntityId, EntityId),
        (Vec<play::AbilityId>, play::AbilityId),
    >,
) {
    type Key = (play::AbilityId, EntityId, EntityId);
    let mut current: std::collections::HashMap<Key, (Vec<play::AbilityId>, play::AbilityId)> =
        std::collections::HashMap::new();
    for a in g.world.auras.iter() {
        if a.def.looks.is_empty() || a.ends <= g.world.now {
            continue;
        }
        let (Some(s), Some(t)) = (g.world.unit(a.source), g.world.unit(a.target)) else {
            continue;
        };
        if !s.alive() || !t.alive() {
            continue;
        }
        let dist2 = i64::from(s.gap_cm(t)).pow(2);
        let active: Vec<play::AbilityId> = a
            .def
            .looks
            .iter()
            .filter(|l| l.holds_at(dist2))
            .map(|l| l.id)
            .collect();
        current.insert((a.def.id, a.source, a.target), (active, a.def.from));
    }
    for (key, (looks, _)) in &current {
        let changed = seen.get(key).is_none_or(|(old, _)| old != looks);
        if !changed {
            continue;
        }
        let (_, source, target) = *key;
        let from = current.get(key).map_or(key.0, |(_, f)| *f);
        if seen.get(key).is_some_and(|(old, _)| !old.is_empty()) {
            look_stops.0.push((source, target, from));
        }
        if !looks.is_empty() {
            fx_cues.0.push(viewer_bodies::fx::FxCue {
                caster: source,
                target: Some(target),
                ability: from,
                on_hit: true,
                ground_pos: None,
                result: None,
                part: viewer_bodies::fx::HitPart::Looks,
                blow: None,
            });
        }
    }
    for (key, (old, from)) in &*seen {
        if !current.contains_key(key) && !old.is_empty() {
            look_stops.0.push((key.1, key.2, *from));
        }
    }
    *seen = current;
}

/// The player's body while using an object: its interact ability's effect
/// scripts play as an ability's do (the jammer's `rewire_disable_low` loops
/// the tool clip `mas_fix_low` with its sound; a statue's
/// `examine_low_short` plays the inventory-use enter, loop and exit), the
/// player turns to the object, and the use's end stops them (the scripts'
/// end parts play then).
fn use_animation(
    g: &mut Game,
    using: &mut Option<play::AbilityId>,
    asks: &mut driven::Asks,
    fx_cues: &mut viewer_bodies::fx::FxCues,
    fx_stops: &mut viewer_bodies::fx::FxStops,
    install: Option<&viewer::SharedInstall>,
    catalog: Option<&viewer::SharedCatalog>,
) {
    let now = g.interact_channel.and_then(|ch| {
        let item = g.interactables.iter().find(|i| i.id == ch.target_id)?;
        Some((item.position, item.use_ability.clone()))
    });
    match (&now, *using) {
        (Some(_), Some(_)) | (None, None) => {}
        (None, Some(id)) => {
            *using = None;
            asks.0
                .push((PLAYER, driven::Ask::Stop, driven::Wait::Seconds(0.0)));
            fx_stops.0.push((PLAYER, Some(id)));
        }
        (Some((at, ability)), None) => {
            if let Some(me) = g.world.unit(PLAYER) {
                let to = |p: [i32; 3]| p.map(|v| v as f32);
                g.facing = targeting::face_yaw(to(me.position), viewer::from_bevy(Vec3::from(*at)));
            }
            let (Some((record_id, name)), Some(install), Some(catalog)) =
                (ability, install, catalog)
            else {
                return;
            };
            let id = play::AbilityId(*record_id);
            static REGISTERED: std::sync::Mutex<Option<std::collections::HashSet<u64>>> =
                std::sync::Mutex::new(None);
            static TABLE: std::sync::OnceLock<Option<fmt_swtor::aam::ActionTable>> =
                std::sync::OnceLock::new();
            let first = REGISTERED
                .lock()
                .map(|mut r| r.get_or_insert_with(Default::default).insert(id.0))
                .unwrap_or(false);
            if first {
                let table = TABLE.get_or_init(|| {
                    swtor_combat_data::actions::table(
                        &install.0,
                        swtor_combat_data::actions::HUMANOID_ACTIONS,
                    )
                    .ok()
                });
                let source = swtor_world::catalog::InstallSource {
                    catalog: &catalog.0,
                    install: &install.0,
                };
                let clips = crate::armory::register_script_plans(
                    &install.0,
                    &catalog.0,
                    &source,
                    table.as_ref(),
                    id,
                    name,
                    "Saber",
                    crate::armory::KitOwner::Player,
                );
                info!("interact: {name} plays its scripts (clips: {clips})");
            }
            *using = Some(id);
            fx_cues.0.push(viewer_bodies::fx::FxCue {
                caster: PLAYER,
                target: None,
                ability: id,
                on_hit: false,
                ground_pos: None,
                result: None,
                part: viewer_bodies::fx::HitPart::Whole,
                blow: None,
            });
            asks.0
                .push((PLAYER, driven::Ask::Use(id), driven::Wait::Seconds(0.0)));
        }
    }
}

#[derive(Default)]
pub struct ResolvedAbilityCache {
    defs: std::collections::HashMap<(String, u8), Option<sim::AbilityDef>>,
    /// The abilities that scripts have characters use, by the record, the
    /// user's rank and the user's level.
    scripted: std::collections::HashMap<(String, i64, u8), std::sync::Arc<ScriptedAbility>>,
}

/// An ability as the character uses it whose script asks for it.
#[derive(Default)]
struct ScriptedAbility {
    /// `None` when the ability does nothing at the moment it is used.
    def: Option<sim::AbilityDef>,
    /// What it keeps on its user for good, such as a watch over their health.
    kept: Vec<sim::aura::AuraDef>,
}

fn read_scripted_ability(
    (install, catalog, armory): (
        &tor_vfs::Install,
        &swtor_world::catalog::PrototypeCatalog,
        &crate::armory::Armory,
    ),
    record: &str,
    rank: i64,
    level: u8,
) -> ScriptedAbility {
    let Ok(fields) = catalog.fields_by_name(install, record) else {
        return ScriptedAbility::default();
    };
    let source = swtor_world::catalog::InstallSource { catalog, install };
    let ability =
        swtor_combat_data::abilities::Ability::from_record(record, &fields).with_effects(&source);
    let caster = swtor_combat_data::combat::Caster {
        off_hand: None,
        attacker: swtor_combat_data::combat::Attacker::Toughness(rank),
        level,
        bonus_damage: 0.0,
        weapon: None,
    };
    let (tables, keys) = (&armory.tables, &armory.keys);
    let kept = swtor_combat_data::auras::passives(&ability, tables, keys, caster);
    let def = swtor_combat_data::combat::definition_from_record(&ability, tables, keys, caster)
        .ok()
        // One that only keeps something on its user is done with that.
        .filter(|def| {
            kept.is_empty()
                || def.damage > 0
                || def.heal.is_some()
                || !def.auras.is_empty()
                || !def.deeds.is_empty()
        })
        .map(|mut def| {
            def.cost = 0; // An enemy has no resource to pay with.
            if def.range == 0 && def.damage > 0 {
                def.range = sim::MELEE_REACH;
            }
            def
        });
    if let Some(def) = &def {
        crate::armory::register_aura_texts(install, &swtor_combat_data::auras::texts(&ability));
        crate::armory::remember_name(def.id, swtor_combat_data::arsenal::display_name(record));
    }
    ScriptedAbility { def, kept }
}

/// The character `caster` uses an ability because their script says so. Only a
/// character with a unit can, and the player never does it for them.
pub(crate) fn use_ability_of_character(
    g: &mut Game,
    cache: &mut ResolvedAbilityCache,
    data: (
        &tor_vfs::Install,
        &swtor_world::catalog::PrototypeCatalog,
        &crate::armory::Armory,
    ),
    caster: &str,
    record: &str,
    target: Option<&str>,
) {
    let by = crate::script_requests::unit_of_one(caster).flatten();
    let Some((by, level, foe)) = by
        .and_then(|id| g.world.unit(id))
        .filter(|u| u.alive())
        .map(|u| (u.id, u.level, u.target))
    else {
        debug!("scripts: {caster} cannot fight, so they do not use {record}");
        return;
    };
    let rank = g.foe_toughness.get(&by).copied().unwrap_or(3);
    let scripted = cache
        .scripted
        .entry((record.to_ascii_lowercase(), rank, level))
        .or_insert_with(|| std::sync::Arc::new(read_scripted_ability(data, record, rank, level)))
        .clone();
    if let Some(unit) = g.world.units.iter_mut().find(|u| u.id == by) {
        let new: Vec<_> = scripted
            .kept
            .iter()
            .filter(|kept| !unit.passives.iter().any(|p| p.id == kept.id))
            .cloned()
            .collect();
        if !new.is_empty() {
            unit.passives = unit.passives.iter().cloned().chain(new).collect();
        }
    }
    let Some(def) = &scripted.def else {
        return;
    };
    let harms = def.damage > 0 && def.heal.is_none();
    let (named, place) = match target {
        Some(target) => crate::script_requests::resolve_hydra_actor_entity(g, Some(target)),
        None => (None, None),
    };
    // Nobody hurts themselves because the script names no target.
    let on = named
        .filter(|on| !harms || *on != by)
        .or(if harms { foe } else { Some(by) });
    if g.world.ability(def.id).is_none() {
        g.world.abilities.push(def.clone());
    }
    let aim = match (on, place) {
        (Some(on), _) => Aim::Target(on),
        (None, Some(at)) => Aim::Ground(viewer::from_bevy(at).map(|v| v / 100.0)),
        (None, None) => return,
    };
    // The script decides when it is used, so a cooldown or a cast that is
    // under way does not stop it.
    if let Err(refusal) = g.world.use_ability(by, def.id, aim)
        && let Some(on) = on
        && !matches!(refusal, Refusal::Dead | Refusal::InvalidTarget)
    {
        g.world.execute(by, on, def.id);
    }
}

pub fn is_kolto_interactable(item: &play::interact::Interactable) -> bool {
    let rec = item.record.to_ascii_lowercase();
    let name = item.name.to_ascii_lowercase();
    let abl = item
        .use_ability
        .as_ref()
        .map_or("", |(_, s)| s.as_str())
        .to_ascii_lowercase();
    rec.contains("kolto") || name.contains("kolto") || abl.contains("kolto")
}

pub fn channel_broken_by_damage(
    interactables: &[play::interact::Interactable],
    target_id: u64,
    events: &[Event],
) -> bool {
    let is_kolto = interactables
        .iter()
        .find(|i| i.id == target_id)
        .is_some_and(is_kolto_interactable);
    if is_kolto {
        return false;
    }
    events
        .iter()
        .any(|e| matches!(e, Event::Hit { on, amount, .. } if *on == PLAYER && *amount > 0))
}

fn resolve_ability_def(
    cache: &mut ResolvedAbilityCache,
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    armory: &crate::armory::Armory,
    abl_record: &str,
    level: u8,
) -> Option<sim::AbilityDef> {
    let key = (abl_record.to_ascii_lowercase(), level.max(1));
    if let Some(cached) = cache.defs.get(&key) {
        return cached.clone();
    }
    let source = swtor_world::catalog::InstallSource { catalog, install };
    let resolved = catalog
        .fields_by_name(install, abl_record)
        .ok()
        .and_then(|fields| {
            let ability = swtor_combat_data::abilities::Ability::from_record(abl_record, &fields)
                .with_effects(&source);
            let caster = swtor_combat_data::combat::Caster {
                off_hand: None,
                attacker: swtor_combat_data::combat::Attacker::Player,
                level: level.max(1),
                bonus_damage: 0.0,
                weapon: None,
            };
            let def = swtor_combat_data::combat::definition_from_record(
                &ability,
                &armory.tables,
                &armory.keys,
                caster,
            )
            .ok()?;
            crate::armory::register_aura_texts(install, &swtor_combat_data::auras::texts(&ability));
            let label = ability
                .name_ref
                .as_ref()
                .and_then(|r| {
                    swtor_combat_data::abilities::english_names(install, &[(def.id, r.clone())])
                        .remove(&def.id)
                })
                .unwrap_or_else(|| swtor_combat_data::arsenal::display_name(abl_record));
            crate::armory::remember_name(def.id, label);
            Some(def)
        });
    cache.defs.insert(key, resolved.clone());
    resolved
}

/// Applies a resolved ability (`def.heal`, `def.regen`, `def.periodic` HoTs,
/// and `def.auras` including `heal_on_apply` and aura HoT ticks) directly in
/// `sim::World`, bypassing GCD/cost gates for Kolto stations and Hydra script
/// ability dispatches. Returns `true` if any heal, periodic, or aura was applied.
pub fn apply_ability_on_world(
    world: &mut sim::World,
    by: EntityId,
    target: EntityId,
    def: &sim::AbilityDef,
) -> bool {
    if world.ability(def.id).is_none() {
        world.abilities.push(def.clone());
    }
    if !world.unit(target).is_some_and(|u| u.alive()) {
        return false;
    }
    let mut applied = false;
    if def.regen > 0
        && let Some(u) = world.units.iter_mut().find(|u| u.id == target)
    {
        let before = u.hp;
        u.hp = (u.hp + u.max_hp * i64::from(def.regen) / 1_000).min(u.max_hp);
        let amount = u.hp - before;
        world.events.push(Event::Healed {
            by,
            on: target,
            ability: def.id,
            amount,
            critical: false,
        });
        applied = true;
    }
    if let Some(h) = def.heal {
        let caster = world
            .unit(by)
            .map_or(sim::resolve::Stats::PLAYER, |u| u.stats);
        let (amount, critical) = sim::resolve::heal(
            h.coefficient,
            h.share.0,
            h.share.1,
            h.standard_health,
            &caster,
            &mut world.rng,
        );
        let (before, after) = {
            let u = world.units.iter_mut().find(|u| u.id == target).unwrap();
            let before = u.hp;
            u.hp = (u.hp + amount).min(u.max_hp);
            (before, u.hp)
        };
        world.events.push(Event::Healed {
            by,
            on: target,
            ability: def.id,
            amount: after - before,
            critical,
        });
        applied = true;
    }
    if let Some(p) = def.periodic {
        let can_apply = p.is_heal
            || world
                .unit(by)
                .zip(world.unit(target))
                .is_some_and(|(a, b)| a.opposes(b));
        if can_apply {
            let interval = p.interval_ms.max(sim::TICK);
            world.periodics.push(sim::PeriodicInstance {
                ability: def.id,
                source: by,
                target,
                tick_amount: p.tick_amount,
                interval_ms: interval,
                next_tick: world.now + interval,
                ends: world.now + p.duration_ms,
                is_heal: p.is_heal,
                attack: def.attack,
                damage_type: def.damage_type,
                can_crit: def.can_crit,
                lifesteal: 0,
                threat_multiplier: def.threat_multiplier,
            });
            applied = true;
        }
    }
    for u in &def.auras {
        let dest = if u.on_self { by } else { target };
        if world.unit(dest).is_some_and(|unit| unit.alive()) {
            world.apply_aura(by, dest, &u.aura);
            applied = true;
        }
    }
    applied
}

fn apply_kolto_fallback_heal(
    world: &mut sim::World,
    ability: play::AbilityId,
    abl_record: &str,
) -> bool {
    let Some(me) = world.units.iter_mut().find(|u| u.id == PLAYER && u.alive()) else {
        return false;
    };
    let before = me.hp;
    let heal_points = (me.max_hp / 2).max(100);
    me.hp = (me.hp + heal_points).min(me.max_hp);
    let amount = me.hp - before;
    crate::armory::remember_name(
        ability,
        swtor_combat_data::arsenal::display_name(abl_record),
    );
    world.events.push(Event::Healed {
        by: PLAYER,
        on: PLAYER,
        ability,
        amount,
        critical: false,
    });
    true
}

/// Whether a script's name for somebody is the record of a character or a group.
fn names_a_character(name: &str) -> bool {
    let kind = name.split('.').next().unwrap_or_default();
    ["npc", "spn", "enc"]
        .iter()
        .any(|k| kind.eq_ignore_ascii_case(k))
}

fn resolve_hydra_ability_actors(
    g: &Game,
    def: &sim::AbilityDef,
    target_record: Option<&str>,
) -> Option<(EntityId, EntityId)> {
    let clean = target_record
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("<none>"))
        .map(|s| s.strip_prefix("a:").unwrap_or(s));
    let is_player_token = clean.is_none_or(|s| {
        s.eq_ignore_ascii_case("instigator")
            || s.eq_ignore_ascii_case("effect target")
            || s.eq_ignore_ascii_case("player")
            || s.eq_ignore_ascii_case("ground_target")
    });
    if is_player_token {
        if def.damage > 0 && def.heal.is_none() {
            return None;
        }
        return Some((PLAYER, PLAYER));
    }
    let wanted = clean?;
    let unit_id = g.world.units.iter().find_map(|u| {
        if !u.alive() || u.id == PLAYER {
            return None;
        }
        let spn_match = g.foe_spawners.get(&u.id).is_some_and(|(spn, enc)| {
            spn.eq_ignore_ascii_case(wanted)
                || enc
                    .as_deref()
                    .is_some_and(|e| e.eq_ignore_ascii_case(wanted))
        });
        let rec_match = g
            .foe_records
            .get(&u.id)
            .is_some_and(|r| r.eq_ignore_ascii_case(wanted));
        (spn_match || rec_match).then_some(u.id)
    });
    match unit_id {
        Some(id) if def.damage == 0 || def.heal.is_some() => Some((id, id)),
        Some(id) => {
            let target_id = g
                .world
                .unit(id)
                .and_then(|u| u.target)
                .or_else(|| {
                    let u = g.world.unit(id)?;
                    g.world
                        .units
                        .iter()
                        .find(|other| other.alive() && g.world.opposes(u, other))
                        .map(|other| other.id)
                })
                .unwrap_or(PLAYER);
            Some((id, target_id))
        }
        // A look or a boon that a script gives a character who cannot fight is
        // not meant for the player.
        None if def.damage == 0 && !names_a_character(wanted) => Some((PLAYER, PLAYER)),
        None => None,
    }
}

fn execute_hydra_ability_request(
    g: &mut Game,
    cache: &mut ResolvedAbilityCache,
    install: Option<&tor_vfs::Install>,
    catalog: Option<&swtor_world::catalog::PrototypeCatalog>,
    armory: Option<&crate::armory::Armory>,
    abl_record: &str,
    target_record: Option<&str>,
) {
    let (Some(install), Some(catalog), Some(armory)) = (install, catalog, armory) else {
        return;
    };
    let Some(def) = resolve_ability_def(
        cache,
        install,
        catalog,
        armory,
        abl_record,
        g.combat_level(),
    ) else {
        if abl_record.to_ascii_lowercase().contains("kolto") {
            apply_kolto_fallback_heal(
                &mut g.world,
                play::rotation::ability(abl_record),
                abl_record,
            );
        }
        return;
    };
    let Some((by, target)) = resolve_hydra_ability_actors(g, &def, target_record) else {
        if def.damage == 0 {
            debug!("scripts: {target_record:?} cannot fight, so nobody uses {abl_record}");
            return;
        }
        // Staged combatants targeting an invisible dummy placeable (`training_dummy_invis_target`)
        // have no sim::Unit target; emit Used only for a non-player armed unit if found.
        if let Some(target_rec) = target_record {
            let dummy_pos = g
                .interactables
                .iter()
                .find(|i| {
                    viewer_area::hydra_runner::actors::target_matches(&i.record, target_rec)
                        || viewer_area::hydra_runner::actors::target_matches(&i.name, target_rec)
                })
                .map(|i| Vec3::from(i.position))
                .or_else(|| {
                    g.npcs
                        .iter()
                        .find(|n| {
                            viewer_area::hydra_runner::actors::target_matches(&n.record, target_rec)
                                || viewer_area::hydra_runner::actors::target_matches(
                                    &n.name, target_rec,
                                )
                        })
                        .map(|n| viewer::to_bevy(n.stands_at()))
                });
            if let Some(dpos) = dummy_pos
                && let Some(caster) = g
                    .world
                    .units
                    .iter()
                    .filter(|u| u.id != PLAYER && u.alive())
                    .min_by(|a, b| {
                        viewer::to_bevy(a.position)
                            .distance_squared(dpos)
                            .total_cmp(&viewer::to_bevy(b.position).distance_squared(dpos))
                    })
                && viewer::to_bevy(caster.position).distance_squared(dpos) <= 45.0 * 45.0
            {
                g.world.events.push(sim::Event::Used {
                    by: caster.id,
                    ability: def.id,
                    at: g.world.now,
                });
            }
        }
        return;
    };
    if def.damage > 0 && def.heal.is_none() && by != target {
        if g.world.ability(def.id).is_none() {
            g.world.abilities.push(def.clone());
        }
        let _ = g.world.use_ability(by, def.id, Aim::Target(target));
    } else {
        let applied = apply_ability_on_world(&mut g.world, by, target, &def);
        if !applied && abl_record.to_ascii_lowercase().contains("kolto") {
            apply_kolto_fallback_heal(&mut g.world, def.id, abl_record);
        }
    }
}

fn execute_placeable_use_ability(
    g: &mut Game,
    cache: &mut ResolvedAbilityCache,
    install: Option<&tor_vfs::Install>,
    catalog: Option<&swtor_world::catalog::PrototypeCatalog>,
    armory: Option<&crate::armory::Armory>,
    use_ability: Option<(u64, String)>,
    is_kolto: bool,
) {
    let Some((abl_id, abl_record)) = use_ability else {
        return;
    };
    let resolved = match (install, catalog, armory) {
        (Some(install), Some(catalog), Some(armory)) => resolve_ability_def(
            cache,
            install,
            catalog,
            armory,
            &abl_record,
            g.combat_level(),
        ),
        _ => None,
    };
    if let Some(def) = resolved {
        let applied = apply_ability_on_world(&mut g.world, PLAYER, PLAYER, &def);
        if is_kolto && !applied {
            apply_kolto_fallback_heal(&mut g.world, def.id, &abl_record);
        }
    } else if is_kolto {
        apply_kolto_fallback_heal(&mut g.world, play::AbilityId(abl_id), &abl_record);
    }
}

/// The area's collision as the sim's line-of-sight test: a weak handle, so
/// the walk keeps sole ownership and can change doors without copying it. The
/// sim gives the exact ends of the line.
struct CollisionSight(std::sync::Weak<viewer::collision::Collision>);

impl sim::Sight for CollisionSight {
    fn blocked(&self, from: [i32; 3], to: [i32; 3]) -> bool {
        let Some(collision) = self.0.upgrade() else {
            return false;
        };
        collision.segment_blocked(
            bevy_to_area(viewer::to_bevy(from)),
            bevy_to_area(viewer::to_bevy(to)),
        )
    }
}

/// How many squares of ground one route search may look at. The far side of
/// a large building is about 300 away.
const ROUTE_EXPANSIONS: usize = 600;
/// Searches running at once.
const ROUTE_SEARCHES: usize = 2;

/// Finished route searches by unit, and how many are still running.
#[derive(Default)]
struct RouteResults {
    running: std::sync::atomic::AtomicUsize,
    done: std::sync::Mutex<std::collections::HashMap<EntityId, Option<Vec<[i32; 3]>>>>,
}

/// The area's collision as the sim's route finder. A search over a dense
/// area takes longer than a frame (up to about a millisecond per square), so
/// each runs in the background.
struct CollisionRoutes {
    collision: std::sync::Weak<viewer::collision::Collision>,
    body: viewer::collision::Body,
    results: std::sync::Arc<RouteResults>,
}

impl sim::route::Routes for CollisionRoutes {
    fn request(&self, who: EntityId, from: [i32; 3], to: [i32; 3]) -> bool {
        use std::sync::atomic::Ordering;
        if self.results.running.load(Ordering::Relaxed) >= ROUTE_SEARCHES {
            return false;
        }
        if let Ok(mut done) = self.results.done.lock() {
            done.remove(&who);
        }
        self.results.running.fetch_add(1, Ordering::Relaxed);
        let (collision, body, results) = (self.collision.clone(), self.body, self.results.clone());
        bevy::tasks::AsyncComputeTaskPool::get()
            .spawn(async move {
                let way = collision.upgrade().and_then(|c| {
                    c.find_path(
                        &body,
                        bevy_to_area(to_bevy(from)),
                        bevy_to_area(to_bevy(to)),
                        ROUTE_EXPANSIONS,
                    )
                });
                let points = way.map(|points| {
                    points
                        .into_iter()
                        .map(|p| viewer::from_bevy(area_to_bevy(p)).map(|x| x.round() as i32))
                        .collect()
                });
                if let Ok(mut done) = results.done.lock() {
                    done.insert(who, points);
                }
                results.running.fetch_sub(1, Ordering::Relaxed);
            })
            .detach();
        true
    }

    fn take(&self, who: EntityId) -> Option<Option<Vec<[i32; 3]>>> {
        self.results.done.lock().ok()?.remove(&who)
    }
}

/// A capsule's feet as the sim keeps a unit's place: whole centimetres.
fn area_place(feet: fmt_swtor::math::V3) -> [i32; 3] {
    viewer::from_bevy(area_to_bevy(feet)).map(|x| x.round() as i32)
}

/// The capsule of a player who rolls to cover, at `here` on the roll's way.
/// The sim already saw that the way is clear, so nothing low on it stops the
/// roll short of the spot, and the feet stay on the floor.
fn roll_motion(collision: &viewer::collision::Collision, here: Vec3) -> viewer::collision::Motion {
    /// How far above or below the straight way the floor may be, in metres.
    const FLOOR_M: f32 = 0.5;
    let mut feet = bevy_to_area(here);
    if let Some(y) = collision
        .floor_y_near(feet, FLOOR_M)
        .filter(|y| (y - feet.y).abs() <= FLOOR_M)
    {
        feet.y = y;
    }
    viewer::collision::Motion {
        feet,
        prev_feet: feet,
        grounded: true,
        last_ground: Some(feet),
        ..Default::default()
    }
}

/// How far a foe's body may be from its unit before it is put at the unit, in
/// metres. At the start of a tick the two are the same to a centimetre: a step,
/// a leap, a knockback and a lift all set both.
const FOE_BODY_APART_M: f32 = 0.5;

/// How often the log may name a body that was not where its unit is, in
/// milliseconds.
const STRAY_LOG_MS: u64 = 5_000;

/// A foe whose body was not where its unit is ([`gather_foe_bodies`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct StrayBody {
    who: EntityId,
    /// Where the body was, in Bevy's metres.
    body: Vec3,
    /// Whether the body took part in the walking.
    active: bool,
}

/// Puts a foe's body at its unit, standing still. This belongs to every move
/// that does not go through the body's own step: a respawn, a reset or a jump.
pub(crate) fn place_foe_body(fw: &mut FoeWalk, unit: &sim::Unit) {
    // One that keeps the height it was placed at counts as grounded without
    // ever having stood on the ground, and must not fall now.
    let keeps_height = fw.motion.grounded && fw.motion.last_ground.is_none();
    fw.motion = viewer::collision::Motion {
        feet: bevy_to_area(to_bevy(unit.position)),
        grounded: keeps_height,
        ..Default::default()
    };
    fw.moving = false;
    fw.walking = false;
    fw.facing_yaw = None;
}

/// Brings the body of every foe in the world back to its unit, if something
/// moved the unit outside the tick, and has it walk again. Without this the
/// body would stay behind as a copy that nothing can hit, while its unit fights
/// on unseen. Returns the ones that were wrong.
pub(crate) fn gather_foe_bodies(
    world: &sim::World,
    foes: &mut std::collections::HashMap<EntityId, FoeWalk>,
) -> Vec<StrayBody> {
    let mut strays = Vec::new();
    for u in &world.units {
        let Some(fw) = foes.get_mut(&u.id) else {
            continue;
        };
        let body = area_to_bevy(fw.motion.feet);
        let apart = body.distance(to_bevy(u.position)) > FOE_BODY_APART_M;
        if fw.active && !apart {
            continue;
        }
        strays.push(StrayBody {
            who: u.id,
            body,
            active: fw.active,
        });
        fw.active = true;
        if apart {
            place_foe_body(fw, u);
        }
    }
    strays
}

/// Whether the log may have another line of its kind at the time `now`.
/// `next_at` is the earliest time for the next one.
fn log_is_due(now: u64, next_at: &mut u64) -> bool {
    // The clock starts over with a new game.
    if now < *next_at && *next_at <= now + STRAY_LOG_MS {
        return false;
    }
    *next_at = now + STRAY_LOG_MS;
    true
}

/// Names the first of `strays` in the log, at most once in [`STRAY_LOG_MS`].
/// `next_at` is the earliest time for the next line.
fn log_strays(g: &Game, strays: &[StrayBody], next_at: &mut u64) {
    let Some(stray) = strays.first() else {
        return;
    };
    if !log_is_due(g.world.now, next_at) {
        return;
    }
    let Some(unit) = g.world.unit(stray.who) else {
        return;
    };
    let name = g
        .foe_records
        .get(&stray.who)
        .or_else(|| g.foe_names.get(&stray.who))
        .map_or("no name", String::as_str);
    warn!(
        "foes: the body of {name} (#{}) was at {:?} and its unit at {:?} (active {}, health {} of {}); {} in this tick",
        stray.who.0,
        stray.body,
        to_bevy(unit.position),
        stray.active,
        unit.hp,
        unit.max_hp,
        strays.len()
    );
}

/// A foe that fell out of the area's geometry and was put back, with both
/// places in Bevy's metres.
#[derive(Debug, Clone, Copy, PartialEq)]
struct FallenFoe {
    who: EntityId,
    from: Vec3,
    to: Vec3,
}

/// Puts a foe back that fell out of the area's geometry. Nothing is left below
/// it to land on, so it would fall for ever and its unit would fight on out of
/// sight. It goes back to where it last stood. One that never stood anywhere
/// goes back to its post, and keeps the height that the area gave it there,
/// because the floor under the post is what is missing.
fn put_foe_back(
    collision: &viewer::collision::Collision,
    body: &viewer::collision::Body,
    fw: &mut FoeWalk,
    unit: &mut sim::Unit,
) -> Option<FallenFoe> {
    let feet = fw.motion.feet;
    if fw.motion.grounded
        || fw.motion.fall_distance < VOID_FALL_M
        || !collision.nothing_below(body, feet)
    {
        return None;
    }
    let ground = fw.motion.last_ground;
    unit.position = match ground {
        Some(ground) => area_place(ground),
        None => unit.brain.as_ref()?.home,
    };
    place_foe_body(fw, unit);
    fw.motion.grounded = ground.is_none();
    Some(FallenFoe {
        who: unit.id,
        from: area_to_bevy(feet),
        to: to_bevy(unit.position),
    })
}

/// Names the first of `fallen` in the log, at most once in [`STRAY_LOG_MS`].
fn log_fallen(g: &Game, fallen: &[FallenFoe], next_at: &mut u64) {
    let Some(foe) = fallen.first() else {
        return;
    };
    if !log_is_due(g.world.now, next_at) {
        return;
    }
    let name = g
        .foe_records
        .get(&foe.who)
        .map_or("no name", String::as_str);
    warn!(
        "foes: {name} (#{}) fell out of the world at {:?} and was put back at {:?}",
        foe.who.0, foe.from, foe.to
    );
}

/// Takes each placed foe's step through its own capsule, so it walks on the
/// floor and around walls instead of through them. `before` is where the units
/// were before the sim's step. Returns those that fell out of the world.
fn step_foe_bodies(
    world: &mut sim::World,
    walk: &mut Walk,
    before: Vec<(EntityId, [i32; 3])>,
    dt: f32,
) -> Vec<FallenFoe> {
    let mut fallen = Vec::new();
    let Walk {
        collision,
        body,
        foes,
        ..
    } = walk;
    for (id, was) in before {
        let (Some(fw), Some(u)) = (
            foes.get_mut(&id),
            world.units.iter_mut().find(|u| u.id == id),
        ) else {
            continue;
        };
        if !fw.active {
            fw.moving = false;
            fw.walking = false;
            continue;
        }
        let delta = to_bevy(u.position) - to_bevy(was);
        if delta.length() > 2.0 {
            // A jump within the step: the capsule goes with it.
            place_foe_body(fw, u);
        } else if delta.length_squared() < 1e-6 && fw.motion.grounded {
            // Stationary grounded enemy: skip redundant capsule collision sweep.
            fw.moving = false;
            fw.walking = false;
        } else {
            collision.step(body, &mut fw.motion, bevy_to_area(delta), dt);
            fw.moving = Vec3::new(delta.x, 0.0, delta.z).length() > 0.02;
            if fw.moving {
                fw.facing_yaw = Some(targeting::face_yaw(
                    was.map(|v| v as f32),
                    u.position.map(|v| v as f32),
                ));
            }
            fw.walking = u.target.is_none()
                && u.brain
                    .as_ref()
                    .and_then(|b| b.patrol.as_ref())
                    .is_some_and(|p| p.walk_speed < sim::ai::PATROL_RUN_SPEED.min(u.speed));
            let feet = area_to_bevy(fw.motion.feet);
            u.position = viewer::from_bevy(feet).map(|x| x.round() as i32);
            fallen.extend(put_foe_back(collision, body, fw, u));
        }
    }
    fallen
}

/// One sim tick: queued intents, movement, hold-to-attack, respawns.
#[allow(clippy::too_many_arguments)]
pub fn step(
    mut game: ResMut<Game>,
    mut walk: ResMut<Walk>,
    (time, area_play, generation): (
        Res<Time<Fixed>>,
        Option<Res<AreaPlay>>,
        Option<Res<openhero_state::AreaGeneration>>,
    ),
    keys: Res<ButtonInput<KeyCode>>,
    (pending, pending_npcs, pending_enemies, door_colliders, unlock_scripts): (
        Option<Res<PendingAreaBuild>>,
        Option<Res<viewer_area::area_stream::PendingAreaNpcs>>,
        Option<Res<crate::armory::PendingAreaEnemies>>,
        Option<Res<viewer_area::area_stream::DynamicDoorColliders>>,
        Option<Res<viewer_area::area_stream::AreaDoorUnlockScripts>>,
    ),
    (mut phase_state, phased_placeables): (
        Option<ResMut<openhero_state::phases::PhaseState>>,
        Option<Res<openhero_state::phases::PhasedPlaceables>>,
    ),
    mut asks: ResMut<driven::Asks>,
    mut combat_sounds: ResMut<driven::CombatSoundQueue>,
    (mut fx_cues, mut fx_stops, mut fx_look_stops, action_fx, mut fx_sounds): (
        ResMut<viewer_bodies::fx::FxCues>,
        ResMut<viewer_bodies::fx::FxStops>,
        ResMut<viewer_bodies::fx::FxLookStops>,
        Option<ResMut<viewer_bodies::fx::ActionFxQueue>>,
        Option<ResMut<viewer_bodies::fx::FxSoundQueue>>,
    ),
    mut held_hits: ResMut<viewer_bodies::held_hits::HeldHits>,
    (locked, mut index, mut commands): (Res<driven::PlayerLocked>, ResMut<QuestIndex>, Commands),
    (shared_install, shared_catalog, armory, mut ledger): (
        Option<Res<viewer::SharedInstall>>,
        Option<Res<viewer::SharedCatalog>>,
        Option<Res<crate::armory::Armory>>,
        Option<ResMut<SpawnLedger>>,
    ),
    (
        mut using,
        mut hydra_state,
        mut ability_cache,
        mut post_step_events,
        mut placeable_epoch,
        mut guard_looks_seen,
        mut gathering,
        mut carried_buf,
        mut engaged_barks,
        mut guard_busy,
        mut stray_log_at,
        mut fallen_log_at,
        mut stick_rest,
    ): (
        Local<Option<play::AbilityId>>,
        Local<CombatHydraState>,
        Local<ResolvedAbilityCache>,
        Local<usize>,
        Local<u64>,
        Local<
            std::collections::HashMap<
                (play::AbilityId, EntityId, EntityId),
                (Vec<play::AbilityId>, play::AbilityId),
            >,
        >,
        Local<GatheringRuntime>,
        Local<Vec<EntityId>>,
        Local<std::collections::HashSet<EntityId>>,
        Local<bool>,
        Local<u64>,
        Local<u64>,
        Local<[f32; 2]>,
    ),
) {
    if pending.is_some() || game.tactical.paused {
        return;
    }
    let area_id = area_play.as_deref().map_or("", |a| a.id.as_str());
    set_current_area_id(area_id);
    let generation = generation.map_or(0, |g| g.0);
    if hydra_state.area != area_id || hydra_state.generation != generation {
        gathering.respawns.clear();
        *hydra_state = CombatHydraState {
            area: area_id.to_string(),
            generation,
            ..Default::default()
        };
    }
    if gathering.area != area_id {
        gathering.area = area_id.to_string();
        gathering.respawns.clear();
    }
    let g = &mut *game;
    tick_gathering_respawns(g, &mut gathering);
    let epoch = viewer_area::hydra_runner::placeable_state_epoch();
    if epoch != *placeable_epoch {
        *placeable_epoch = epoch;
        sync_hydra_placeable_states(
            g,
            &mut walk,
            door_colliders.as_deref(),
            unlock_scripts.as_deref(),
            phase_state.as_deref(),
        );
    }
    if g.talk.is_some() {
        return;
    }
    // A defeated player is out of the fight until the way back opens.
    let defeated = g.defeat.is_some();
    sync_weapon_style(g);
    let (now, busy) = (g.world.now, busy_until(&g.world));
    // Lifts and platforms move first, with whoever stands on them, so that
    // the steps below are only what each one walks.
    let player_carried = walk.advance_platforms(time.delta_secs(), &mut carried_buf);
    if player_carried && let Some(me) = g.world.units.iter_mut().find(|u| u.id == PLAYER) {
        me.position = area_place(walk.motion.feet);
    }
    for &id in carried_buf.iter() {
        if let Some(foe) = walk.foes.get(&id)
            // One kept out of the fight rides along too.
            && let Some(unit) = g
                .world
                .units
                .iter_mut()
                .chain(&mut g.phased_units)
                .find(|u| u.id == id)
        {
            unit.position = area_place(foe.motion.feet);
        }
    }
    // Where the sim has the player, to hand the area the step it takes.
    let before = g.world.unit(PLAYER).map(|u| u.position);
    // A test script's `tp:` moves the player as a teleport (the capsule
    // follows below).
    if let Some(to) = SCRIPT_TP.lock().ok().and_then(|mut t| t.take())
        && let Some(me) = g.world.units.iter_mut().find(|u| u.id == PLAYER)
    {
        me.position = to;
    }
    // And every foe the area placed, for theirs. What moved one since the last
    // tick moved only its unit, so its body is brought there first.
    let strays = gather_foe_bodies(&g.world, &mut walk.foes);
    log_strays(g, &strays, &mut stray_log_at);
    let foes_before: Vec<(EntityId, [i32; 3])> = walk
        .foes
        .keys()
        .filter_map(|id| g.world.unit(*id).map(|u| (*id, u.position)))
        .collect();
    let held_busy = g.queue.held().map_or(busy, |p| busy_until_for(&g.world, p));
    if let Some(p) = g.queue.ready(now, held_busy) {
        fire(g, p);
    }
    let skipped = if defeated {
        None
    } else {
        crate::tactical::use_next(g, locked.0)
    };
    if g.menu.gameplay.autoplay {
        autoplay(g, locked.0);
    }
    let guard = hold_guard(g, &mut guard_busy);
    let mut intents: Vec<(EntityId, Intent)> = guard
        .into_iter()
        .chain(g.queued.drain(..))
        .map(|i| (PLAYER, i))
        .collect();
    // A full-body attack, a hard landing or a death holds the player still.
    if g.movement != (0.0, 0.0) && !locked.0 && !defeated {
        intents.push((
            PLAYER,
            Intent::Move {
                x: g.movement.0,
                y: g.movement.1,
            },
        ));
    }
    if defeated {
        // Nothing the player holds reaches the sim while they are down.
        intents.clear();
        g.queued.clear();
    }
    let basic = g.basic;
    // Action Mode Light/Heavy Attack charge tick (holds > 250 ms enter Heavy Charge;
    // reaching 1200 ms melee / 1400 ms ranged auto-fires Full Heavy Attack).
    if charges_attacks(g)
        && !g.ability_wheel.open
        && !defeated
        && let Some(ev) = g.attack_charge.tick(now)
    {
        match ev {
            play::attack::AttackEvent::HeavyChargeStart => {
                intents.push((PLAYER, Intent::HeavyChargeStart));
            }
            play::attack::AttackEvent::FullHeavyAttack { charge_ms } => {
                let attack_aim = swing_aim(g, basic);
                intents.push((
                    PLAYER,
                    Intent::HeavyAttack {
                        ability: basic,
                        aim: attack_aim,
                        charge_ms,
                        full: true,
                    },
                ));
            }
            play::attack::AttackEvent::HeavyChargeCancelled => {
                intents.push((PLAYER, Intent::HeavyChargeCancel));
            }
            _ => {}
        }
    }
    // A button press this tick goes first; the held attack waits for the next GCD.
    let pressed_use = intents.iter().any(|(_, i)| matches!(i, Intent::Use { .. }));
    // An attack that has swings or shots left makes the next one for a press, or
    // all of them while the button is held. An attack from the quickbar, the
    // rotation or Autoplay is made whole, because nobody clicks for the rest.
    let one_swing = one_swing_per_press(g).filter(|_| !pressed_use);
    if let Some(u) = g.world.units.iter_mut().find(|u| u.id == PLAYER) {
        u.one_swing_at_a_time = one_swing;
    }
    // The rest of an attack is lost when another weapon or style brings another
    // basic attack.
    if g.world
        .waiting_attack(PLAYER)
        .is_some_and(|attack| attack != basic)
    {
        g.world.drop_waiting_swings(PLAYER);
    }
    // How the player asked for the next swing, and whether only a held button
    // starts the attack of this tick.
    let mut swing_asked = Asked::Press;
    let mut from_hold = false;
    // Each shot goes where the player aims now. A shot that cannot be fired there
    // goes on waiting, and so does the click that asked for it.
    let next_shot = ranged_basic(g).then(|| swing_aim(g, basic));
    if !g.world.has_waiting_swings(PLAYER) {
        g.repeat.drop_swings();
    } else if g.world.next_swing_ready(PLAYER)
        && !pressed_use
        && !defeated
        && !g.ability_wheel.open
        && next_shot.is_none_or(|aim| g.world.can_fire_next_shot(PLAYER, aim))
        && let Some(asked) = g.repeat.take_swing()
    {
        swing_asked = asked;
        let next = next_shot.map_or(Intent::NextSwing, |aim| Intent::NextShot { aim });
        intents.push((PLAYER, next));
    }
    if pressed_use || defeated || one_swing.is_none() {
        g.repeat.forget_click();
    }
    // With charged attacks the button is held here only for those swings, and
    // a click that waits makes a light attack.
    let charges = one_swing.is_some() && charges_attacks(g);
    if charges
        && !g.repeat.is_held()
        && g.repeat.wants_attack(now)
        && !g.ability_wheel.open
        && g.attack_charge.take_light(now)
    {
        g.repeat.forget_click();
        g.action_reticle_pulse = 1.0;
        let aim = swing_aim(g, basic);
        intents.push((
            PLAYER,
            Intent::LightAttack {
                ability: basic,
                aim,
            },
        ));
    }
    let repeats = g.repeat.wants_attack(now) && !charges;
    // The ability wheel holds it back.
    if repeats && !pressed_use && !defeated && !g.ability_wheel.open {
        let auto_target = auto_target_for_attack(g, basic);
        if let Some(t) = auto_target {
            intents.push((PLAYER, Intent::SetTarget(Some(t))));
        }
        let attack_aim = aim_for(g, basic);
        let ready = match auto_target {
            Some(t) => g.world.check(PLAYER, basic, Some(t)).is_ok(),
            None => g.world.check_aim(PLAYER, basic, attack_aim).is_ok(),
        };
        if ready {
            from_hold = !g.repeat.take_click();
            g.repeat.forget_click();
            crate::tactical::engage(g, basic, auto_target.map_or(attack_aim, Aim::Target));
            intents.push((
                PLAYER,
                Intent::Use {
                    ability: basic,
                    aim: attack_aim,
                },
            ));
        }
    }
    // In natural cover the body faces the way the cover does ([`cover_yaw`]),
    // so an attack made from it turns to where the action camera looks.
    let attacks = intents.iter().any(|(_, i)| {
        matches!(
            i,
            Intent::Use { .. }
                | Intent::LightAttack { .. }
                | Intent::HeavyAttack { .. }
                | Intent::NextShot { .. }
        )
    });
    // An attack along the crosshair turns the character that way too.
    let along = intents.iter().rev().find_map(|(_, i)| match *i {
        Intent::Use {
            ability,
            aim: Aim::Facing(way),
        }
        | Intent::LightAttack {
            ability,
            aim: Aim::Facing(way),
        }
        | Intent::HeavyAttack {
            ability,
            aim: Aim::Facing(way),
            ..
        } if attacks_freely(g, ability) => Some((ability, way)),
        Intent::NextShot {
            aim: Aim::Facing(way),
        } if attacks_freely(g, basic) => Some((basic, way)),
        _ => None,
    });
    if along.is_some() {
        g.action_soft_aim_yaw = None;
    }
    if along.is_some()
        || (attacks
            && action_camera(g)
            && g.world
                .unit(PLAYER)
                .is_some_and(|u| u.cover_facing_deg.is_some()))
    {
        g.facing = g.rig.yaw;
    }
    // Using an ability on a target turns you to face it (when auto_face_target is enabled).
    let tuned_combat = viewer::tune::Movement::current();
    if g.menu.gameplay.auto_face_target && tuned_combat.auto_face_target > 0.5 {
        let aimed_at = intents.iter().find_map(|(_, i)| match *i {
            Intent::Use {
                ability,
                aim: aim @ Aim::Target(_),
            } => faced_by(g, ability, aim),
            Intent::NextShot {
                aim: aim @ Aim::Target(_),
            } => faced_by(g, basic, aim),
            Intent::Use {
                ability,
                aim: Aim::None,
            } => {
                let target = g.world.unit(PLAYER).and_then(|u| u.target);
                faced_by(g, ability, target.map_or(Aim::None, Aim::Target))
            }
            _ => None,
        });
        if let (Some(me), Some(t)) = (g.world.unit(PLAYER), aimed_at.and_then(|t| g.world.unit(t)))
        {
            let to = |p: [i32; 3]| p.map(|v| v as f32);
            g.facing = targeting::face_yaw(to(me.position), to(t.position));
        }
    }
    let jumping = intents.iter().any(|(_, i)| matches!(i, Intent::Jump));
    // SWTOR Sprint is a toggleable out-of-combat aura (+35% base speed) that
    // suspends automatically in combat via `World::speed_of`.
    let sprint_pct = (tuned_combat.sprint_share * 100.0).round().max(100.0) as u32;
    let sprint_id = play::rotation::ability("abl.player.sprint");
    let want_sprint = g.sprinting && !g.walking;
    let has_sprint = g
        .world
        .auras_on(PLAYER)
        .any(|a| a.def.id == sprint_id && a.def.speed == Some(sprint_pct));
    if want_sprint && !has_sprint {
        g.world
            .apply_aura(PLAYER, PLAYER, &sim::aura::sprint_aura(sprint_pct));
    } else if !want_sprint && g.world.auras_on(PLAYER).any(|a| a.def.id == sprint_id) {
        g.world.remove_aura(PLAYER, sprint_id);
    }
    let play = &g.menu.gameplay;
    g.world.damage_scale = sim::DamageScale {
        weapon: play.weapon_damage,
        power: play.power_damage,
        enemies: play.enemy_damage,
        allies: play.companion_damage,
    };
    if let Some(me) = g.world.units.iter_mut().find(|u| u.id == PLAYER) {
        me.facing_deg = g.facing.to_degrees().rem_euclid(360.0).round() as i32;
        me.god_mode = g.menu.gameplay.god_mode;
        if me.god_mode && me.hp < me.max_hp {
            me.hp = me.max_hp;
        }
        me.speed = if g.walking {
            sim::WALK_SPEED
        } else {
            sim::BASE_RUN_SPEED
        };
    }
    match g.frame.stick_pace {
        Some(pace) => walk_by_stick(&g.world, &mut intents, pace, &mut stick_rest),
        None => *stick_rest = [0.0; 2],
    }
    if *post_step_events > 0 {
        let keep = g.world.events.len().saturating_sub(*post_step_events);
        g.world.events.truncate(keep);
        *post_step_events = 0;
    }
    // Only now: the lines above take the last step's extras off the end.
    g.world.events.extend(skipped);
    if !defeated {
        let requests = viewer_area::hydra_runner::take_ability_requests();
        for request in requests {
            let (install, catalog, armory) = (
                shared_install.as_deref().map(|s| &*s.0),
                shared_catalog.as_deref().map(|c| &*c.0),
                armory.as_deref(),
            );
            if let Some(caster) = &request.caster {
                if let (Some(install), Some(catalog), Some(armory)) = (install, catalog, armory) {
                    use_ability_of_character(
                        g,
                        &mut ability_cache,
                        (install, catalog, armory),
                        caster,
                        &request.ability,
                        request.target.as_deref(),
                    );
                }
                continue;
            }
            execute_hydra_ability_request(
                g,
                &mut ability_cache,
                install,
                catalog,
                armory,
                &request.ability,
                request.target.as_deref(),
            );
        }
    }
    g.world.sight = (!walk.collision.is_empty())
        .then(|| sim::SightHook::new(CollisionSight(std::sync::Arc::downgrade(&walk.collision))));
    static ROUTES: std::sync::OnceLock<std::sync::Arc<RouteResults>> = std::sync::OnceLock::new();
    g.world.routes = (!walk.collision.is_empty()).then(|| {
        sim::route::RouteHook::new(CollisionRoutes {
            collision: std::sync::Arc::downgrade(&walk.collision),
            body: walk.body,
            results: ROUTES.get_or_init(Default::default).clone(),
        })
    });
    crate::exhaustion::step(g, area_id);
    let (was_casting, was_leaping) = g.world.unit(PLAYER).map_or((None, false), |u| {
        (u.caster.activating, u.leaping.is_some())
    });
    // The unit in the way of an attack along the crosshair, before it moves.
    let along = along.map(|(ability, way)| {
        let reach = g
            .world
            .ability(ability)
            .map_or(0, |d| g.world.reach_of(PLAYER, d));
        (ability, g.world.along(PLAYER, reach, way))
    });
    g.world.step(&intents);
    let charged = intents
        .iter()
        .any(|(who, i)| *who == PLAYER && matches!(i, Intent::HeavyAttack { .. }));
    swing_ways::set(swing_way(g));
    for e in &g.world.events {
        match *e {
            Event::Used {
                by: PLAYER,
                ability,
                ..
            } => {
                let split = one_swing.is_some_and(|basic| basic == ability && !charged);
                // A gun plays one shot of its clip at a time. An attack that the
                // simulation did not split plays its clip whole.
                let shoots = ranged_attack(&g.world, ability);
                let shot = split && shoots && g.world.has_waiting_swings(PLAYER);
                driven::play_player_shot(shot.then_some((ability, 0)));
                let waits = split && !ranged_basic(g);
                let blows = g
                    .world
                    .ability(ability)
                    .map_or(1, |d| d.follow_ups.len() as u32 + 1);
                driven::wait_for_player_swings(waits.then_some((ability, blows)));
                // A charged attack keeps its own swing. So does the flurry of
                // a held button, when a click makes one swing.
                swing_ways::attack_began(!charged && !(waits && from_hold));
            }
            Event::Swing {
                by: PLAYER,
                ability,
            } => driven::allow_player_swing(ability, swing_asked),
            Event::Shot {
                by: PLAYER,
                ability,
                number,
            } => driven::play_player_shot(Some((ability, number))),
            _ => {}
        }
    }
    let shots = player_shots(&g.world, was_casting);
    show_recoil(g, &shots);
    // A roll to a natural cover spot, with its last step.
    let rolls_to_cover = g.world.unit(PLAYER).is_some_and(|u| {
        u.cover_point.is_some() && u.alive() && (was_leaping || u.leaping.is_some())
    });
    let casting_or_channeling = g
        .world
        .unit(PLAYER)
        .is_some_and(|u| u.caster.activating.is_some());
    // The sim moves the player in the plane; the area decides how much of
    // that it allows, and where the floor is under the feet.
    if let Some(at) = g.world.unit(PLAYER).map(|u| u.position) {
        let here = to_bevy(at);
        if walk.collision.is_empty() {
            walk.motion.feet = bevy_to_area(here);
        } else {
            let delta = here - to_bevy(before.unwrap_or(at));
            if rolls_to_cover {
                walk.motion = roll_motion(&walk.collision, here);
            } else if delta.length() > 2.0 {
                // A respawn or a teleport: the capsule goes with it.
                walk.motion = viewer::collision::Motion {
                    feet: bevy_to_area(here),
                    ..Default::default()
                };
            } else {
                // Jump launch speed and gravity from `data/tuning/movement.txt`.
                let tuned = viewer::tune::Movement::current();
                walk.body.jump = tuned.jump_speed.max(0.0);
                walk.body.gravity = tuned.gravity.max(0.1);
                if jumping {
                    walk.jump();
                }
                walk.step_with_cast_state(delta, time.delta_secs(), casting_or_channeling);
                if std::env::var_os("OPENHERO_WALK_LOG").is_some() && delta.length() > 0.0001 {
                    info!(
                        "walklog sim {here:?} feet {:?} delta {delta:?}",
                        walk.motion.feet
                    );
                }
                if walk.motion.unstuck_triggered {
                    // Wedged between two slopes: let them jump out.
                    walk.motion.grounded = walk.motion.slipping;
                    walk.motion.velocity_y = 0.0;
                    walk.motion.velocity_xz = [0.0, 0.0];
                    walk.motion.falling = false;
                    walk.motion.slipping = false;
                    walk.motion.stuck_timer = 0.0;
                    g.log.push("unstuck recovery triggered".into());
                }
                put_back_from_the_void(g, &mut walk);
            }
            let level = g.combat_level();
            if let Some(me) = g.world.units.iter_mut().find(|u| u.id == PLAYER) {
                // Keep all three coordinates (including capsule floor height in
                // centimetres) in sync so `near_npc` works across decks/stairs.
                me.position = area_place(walk.motion.feet);
                // Abilities that need their user on the ground
                // (`ablRequiresGroundedCaster`) are refused in the air.
                me.airborne = !walk.motion.grounded;
                me.level = level;
            }
        }
    }
    // Advance any active timed placeable interaction channel. Moving,
    // jumping or taking damage breaks it off, as an object's use does in
    // SWTOR (Kolto healing stations are protected from damage-break in active
    // boss combat).
    if let Some(ch) = g.interact_channel {
        let pos = walk.feet(&g.world).map_or([0.0; 3], |v| [v.x, v.y, v.z]);
        let hurt = channel_broken_by_damage(&g.interactables, ch.target_id, &g.world.events);
        // Nothing can be gained while a scene holds saving back, so the object
        // stays as it is for later.
        if ch.broken_by_move(pos) || jumping || hurt || g.saves_held() {
            g.interact_channel = None;
            g.log.push("interaction cancelled".into());
        } else if ch.finished(g.world.now) {
            g.interact_channel = None;
            if let Some(n) = g.interactables.iter().position(|i| i.id == ch.target_id)
                && g.interactables[n].kind == play::interact::InteractableKind::Door
            {
                toggle_door_at(g, &mut walk, n, door_colliders.as_deref());
            }
            g.used_object = Some(ch.target_id);
        } else if let Some(install) = shared_install.as_deref()
            && g.interactables.iter().any(|item| {
                let ability = item.use_ability.as_ref().map(|(_, name)| name.as_str());
                item.id == ch.target_id
                    && swtor_story::placeables::gathering_skill_of(&item.record, ability).is_some()
            })
        {
            // What the player finds comes from the list of all items.
            gathering.read_items(&install.0);
        }
    }
    use_animation(
        g,
        &mut using,
        &mut asks,
        &mut fx_cues,
        &mut fx_stops,
        shared_install.as_deref(),
        shared_catalog.as_deref(),
    );
    guard_looks(g, &mut fx_cues, &mut fx_look_stops, &mut guard_looks_seen);
    // An object used to the end: its use counts for the missions naming
    // it, and one that is destroyed by it is a kill for "Destroy the …"
    // tasks and leaves the scene.
    // An area exit used: its trip starts next frame, and it counts for
    // no mission.
    if let Some(id) = g.used_object
        && g.interactables
            .iter()
            .any(|i| i.id == id && i.kind == play::interact::InteractableKind::AreaExit)
    {
        g.used_object = None;
        let from = walk.feet(&g.world).map_or([0.0; 3], |v| [v.x, v.y, v.z]);
        viewer_area::area_exits::ask(id, from);
    }
    // An elevator panel used: its window opens next frame.
    if let Some(id) = g.used_object
        && viewer_area::elevators::ask(id)
    {
        g.used_object = None;
        let name = g
            .interactables
            .iter()
            .find(|i| i.id == id)
            .map(|i| i.name.clone())
            .unwrap_or_default();
        g.log.push(format!("used {name}"));
    }
    if let Some(id) = g.used_object.take()
        && let Some(n) = g.interactables.iter().position(|i| i.id == id)
    {
        let item = &g.interactables[n];
        let (record, destroys, at) = (item.record.clone(), item.destroys, item.position);
        let door = item.kind == play::interact::InteractableKind::Door;
        let chest = item.kind == play::interact::InteractableKind::LootChest;
        let mailbox = item.kind == play::interact::InteractableKind::Mailbox
            || record.to_ascii_lowercase().contains("mailbox");
        let use_ability = item.use_ability.clone();
        let kolto = is_kolto_interactable(item);
        if !door {
            let line = format!("completed {}", item.name);
            g.log.push(line);
        }
        if mailbox {
            let settings_dir = ::input::settings_dir();
            let char_id = (openhero_state::hooks().current_toon)().map_or_else(
                || swtor_story::save::DEFAULT_CHAR_ID.to_string(),
                |id| id.to_string(),
            );
            interact_mailbox(g, settings_dir.as_deref(), &char_id, Some(&mut commands));
        }
        if !chest && (use_ability.is_some() || kolto) {
            let before_events = g.world.events.len();
            execute_placeable_use_ability(
                g,
                &mut ability_cache,
                shared_install.as_deref().map(|s| &*s.0),
                shared_catalog.as_deref().map(|c| &*c.0),
                armory.as_deref(),
                use_ability.clone(),
                kolto,
            );
            *post_step_events += g.world.events.len().saturating_sub(before_events);
        }
        if let Some(skill) = swtor_story::placeables::gathering_skill_of(
            &record,
            use_ability.as_ref().map(|(_, a)| a.as_str()),
        ) {
            let items = gathering.items(shared_install.as_deref().map(|s| &s.0));
            let settings_dir = ::input::settings_dir();
            let char_id = (openhero_state::hooks().current_toon)().map_or_else(
                || swtor_story::save::DEFAULT_CHAR_ID.to_string(),
                |id| id.to_string(),
            );
            harvest_gathering_node(
                g,
                &mut gathering,
                id,
                at,
                skill,
                settings_dir.as_deref(),
                &char_id,
                &items,
                Some(&mut commands),
            );
            tick_missions(
                g,
                &record,
                true,
                &mut index,
                shared_install.as_deref().map(|s| &s.0),
                shared_catalog.as_deref().map(|c| &c.0),
            );
        } else {
            if chest {
                if let Some(script) = g
                    .object_scripts
                    .get(&id)
                    .filter(|script| script.event_named("On Loot").is_some())
                {
                    viewer_area::hydra_runner::enqueue_custom(
                        &script.name,
                        "On Loot",
                        area_id,
                        false,
                    );
                }
                g.loot_request = Some(crate::loot::chest_entity_id(id));
            }
            // An object whose record names a script runs its "On Use": a
            // conversation it plays counts the use when it ends, so the
            // mission moves with the scene (the council door's scene).
            let quests_before = g.world.quests.clone();
            let scripted = (!destroys || door)
                && match (
                    index.loaded(),
                    shared_install.as_deref(),
                    shared_catalog.as_deref(),
                ) {
                    (Some(missions), Some(install), Some(catalog)) => (openhero_state::hooks()
                        .run_on_use)(
                        g,
                        &record,
                        area_id,
                        missions,
                        &install.0,
                        &catalog.0,
                        Some(at),
                    ),
                    _ => false,
                };
            // Without a change there is nothing that could count twice.
            let before = (quests_before != g.world.quests).then(|| quests_before.clone());
            g.object_use = None;
            if scripted {
                // Counted as the conversation ends.
                g.object_use = Some((record.clone(), quests_before));
            } else if destroys && !door && !chest {
                g.interactables[n].restricted = true;
                g.destroyed_objects.insert(id);
                g.destroyed_spots.push(at);
            }
            if kolto {
                // Single-use Kolto healing stations are consumed once activated,
                // while normal non-Kolto terminals remain reusable.
                g.interactables[n].restricted = true;
            }
            // A destroyed object counts once: as its death where a task has it
            // destroyed (such a task also names it to use), else as its use.
            let as_death = destroys && index.loaded().is_some_and(|m| !m.kills(&record).is_empty());
            if !scripted {
                tick_missions_since(
                    g,
                    &record,
                    !as_death,
                    before.as_ref(),
                    &mut index,
                    shared_install.as_deref().map(|s| &s.0),
                    shared_catalog.as_deref().map(|c| &c.0),
                );
            }
            if let (Some(ps), Some(pp)) = (phase_state.as_deref_mut(), phased_placeables.as_deref())
            {
                let mission_state = index
                    .loaded()
                    .and_then(|m| m.phase_state_object(&record, &g.world.quests));
                object_use::finish_use(
                    g,
                    ps,
                    pp,
                    object_use::Use {
                        id,
                        area: area_id,
                        mission_state,
                    },
                    chest.then(|| crate::loot::chest_entity_id(id)),
                );
            }
        }
    }
    let fallen = step_foe_bodies(&mut g.world, &mut walk, foes_before, time.delta_secs());
    log_fallen(g, &fallen, &mut fallen_log_at);
    let now = g.world.now;
    held_hits.sim_step(now);
    // A landing carried by a projectile shows when the projectile lands, as
    // the client holds an event until its projectile collides. Its result
    // still goes to the scripts at once. Each blow of a ranged attack waits for
    // its own bolt.
    let blows = viewer_bodies::held_hits::number_blows(&g.world.events, |a| {
        ranged_attack(&g.world, a) && !one_shot_for_all(&g.world.events, a)
    });
    let drawn = bolts_drawn(&g.world.events, &blows);
    let (shown_now, mut held) =
        viewer_bodies::held_hits::split_events(&g.world.events, &blows, |a| {
            g.world.ability(a).is_some_and(|d| d.travel.is_some())
                || viewer_bodies::fx::ability_launches_projectile(a)
                || drawn.contains(&a)
        });
    driven::asks_from_events_at(&shown_now, now, &mut asks);
    if let Some(mut queue) = action_fx {
        // The sparks of a blocked melee blow wait for the weapons to meet.
        let at_once: Vec<Event> = shown_now
            .iter()
            .filter(|e| !clashes_later(&g.world, e))
            .cloned()
            .collect();
        viewer_bodies::fx::push_action_fx_events(&at_once, g.world.rules, &mut queue);
    }
    for h in &mut held {
        let mut reactions = driven::Asks::default();
        driven::asks_from_events_at(&h.events, now, &mut reactions);
        h.asks = reactions.0;
    }
    if std::mem::take(&mut g.holster) {
        info!("holster: the player draws or puts away their weapon");
        asks.0
            .push((PLAYER, driven::Ask::Holster, driven::Wait::Seconds(0.0)));
    }
    // The attack button's press draws the weapon. A light attack only starts
    // when the button is let go, which would show the blade late.
    if g.rig.mode == Mode::Action && g.attack_charge.is_pressed() {
        asks.0
            .push((PLAYER, driven::Ask::Fight, driven::Wait::Seconds(0.0)));
    }
    // Prune expired or cancelled enemy telegraphs each tick.
    g.action_telegraphs
        .retain(|t| t.until_ms > now && g.world.unit(t.by).is_some_and(|u| u.alive()));
    let action_tuned = viewer::tune::ActionMode::current();
    follow_free_shot(g, &walk);
    // The attack along the crosshair, and who it is drawn at. The target the
    // player had before is not touched by it.
    let along = along.map(|(ability, ahead)| (ability, struck_along(&g.world, ability, ahead)));
    let attacked = |e: &Event| match *e {
        Event::Used { by, ability, .. } | Event::Shot { by, ability, .. } if by == PLAYER => {
            g.world.ability(ability).is_some_and(|d| harms(&g.world, d))
        }
        _ => false,
    };
    if g.world.events.iter().any(attacked) {
        g.struck_along = along.and_then(|(ability, struck)| Some((ability, struck?)));
    }
    // How the player aimed an ability in this step.
    let aimed = |ability: AbilityId| {
        intents.iter().rev().find_map(|(who, i)| match *i {
            Intent::Use { ability: a, aim } if *who == PLAYER && a == ability => Some(aim),
            _ => None,
        })
    };
    for (at, e) in g.world.events.iter().enumerate() {
        match *e {
            Event::CastBroken { by, ability } => {
                fx_stops.0.push((by, Some(ability)));
                g.action_telegraphs
                    .retain(|t| !(t.by == by && t.ability == ability));
            }
            Event::Interrupted { who, ability, .. } => {
                fx_stops.0.push((who, Some(ability)));
                g.action_telegraphs
                    .retain(|t| !(t.by == who && t.ability == ability));
                if let Some(u) = g.world.unit(who) {
                    combat_sounds.0.push(driven::CombatSoundEvent::one_shot(
                        swtor_combat_data::combat_audio::SHIELD_ABSORB,
                        to_bevy(u.position),
                        0.55,
                    ));
                }
            }
            Event::Blocked {
                by, on, perfect, ..
            } if clashes_later(&g.world, e) && !held.iter().any(|h| h.holds_event(at)) => {
                // `show_block_contacts` goes on when the weapons meet.
                asks.wait_for_contact(by, on, perfect);
            }
            Event::Blocked {
                on,
                perfect,
                ability,
                ..
            } if g.world.rules.block => {
                let pos = g.world.unit(on).map_or(Vec3::ZERO, |u| to_bevy(u.position));
                let mut sounds = driven::CombatSoundQueue::default();
                if perfect {
                    crate::play_action_cue(
                        openhero_state::ActionSoundCue::PerfectBlockChime,
                        pos,
                        &mut sounds,
                    );
                    if on == PLAYER {
                        g.action_hitstop_secs = action_tuned.hitstop_ms as f32 / 1000.0;
                        g.action_camera_shake = action_tuned.hitstop_camera_kick_deg;
                        g.action_camera_shake_phase = 0.0;
                    }
                } else if g.world.turns_bolt(on, ability) {
                    // A bolt does not clash with the blade. The attack's script
                    // mostly has the sound of the deflection itself.
                    if !viewer_bodies::fx::ability_sounds_deflection(ability) {
                        use swtor_combat_data::combat_audio as ca;
                        for sound in [ca::SABER_DEFLECT_1, ca::SABER_DEFLECT_2] {
                            sounds
                                .0
                                .push(driven::CombatSoundEvent::one_shot(sound, pos, 0.70));
                        }
                    }
                } else {
                    crate::play_action_cue(
                        openhero_state::ActionSoundCue::BlockClash,
                        pos,
                        &mut sounds,
                    );
                }
                // The clash of a blocked shot waits for its bolt.
                match held.iter_mut().find(|h| h.holds_event(at)) {
                    Some(h) => h.sounds.append(&mut sounds.0),
                    None => combat_sounds.0.append(&mut sounds.0),
                }
            }
            Event::Bashed {
                by,
                on,
                interrupted,
            } if g.world.rules.bash => {
                let pos = g.world.unit(on).map_or(Vec3::ZERO, |u| to_bevy(u.position));
                if interrupted {
                    crate::play_action_cue(
                        openhero_state::ActionSoundCue::BashInterruptChime,
                        pos,
                        &mut combat_sounds,
                    );
                    if by == PLAYER {
                        g.action_hitstop_secs = action_tuned.hitstop_ms as f32 / 1000.0;
                        g.action_camera_shake = action_tuned.hitstop_camera_kick_deg;
                        g.action_camera_shake_phase = 0.0;
                    }
                } else {
                    crate::play_action_cue(
                        openhero_state::ActionSoundCue::BashHit,
                        pos,
                        &mut combat_sounds,
                    );
                }
            }
            Event::HeavyImpact {
                by,
                off_balance_exploit,
                ..
            } if g.world.rules.light_heavy && off_balance_exploit && by == PLAYER => {
                g.action_hitstop_secs = action_tuned.hitstop_ms as f32 / 1000.0;
                g.action_camera_shake = action_tuned.hitstop_camera_kick_deg;
                g.action_camera_shake_phase = 0.0;
            }
            Event::Headshot { by, .. } if by == PLAYER => {
                g.action_reticle_pulse = 1.0;
            }
            Event::Dodged { who, .. } if g.world.rules.dodge && who == PLAYER => {
                let pos = g
                    .world
                    .unit(who)
                    .map_or(Vec3::ZERO, |u| to_bevy(u.position));
                crate::play_action_cue(
                    openhero_state::ActionSoundCue::RollDodgeWhoosh,
                    pos,
                    &mut combat_sounds,
                );
            }
            Event::ManeuverNotReady { who, .. } if who == PLAYER => {
                let pos = g
                    .world
                    .unit(who)
                    .map_or(Vec3::ZERO, |u| to_bevy(u.position));
                crate::play_action_cue(
                    openhero_state::ActionSoundCue::NotReadyThud,
                    pos,
                    &mut combat_sounds,
                );
            }
            Event::BrokeFree { who, .. } if g.world.rules.break_free && who == PLAYER => {
                let pos = g
                    .world
                    .unit(who)
                    .map_or(Vec3::ZERO, |u| to_bevy(u.position));
                crate::play_action_cue(
                    openhero_state::ActionSoundCue::BreakFreeShatter,
                    pos,
                    &mut combat_sounds,
                );
            }
            Event::Telegraph {
                by,
                ability,
                kind,
                center,
                radius_cm,
                until,
            } if match kind {
                // Yellow sparks tell the player to block, and red to bash.
                sim::TelegraphKind::YellowSparks => g.world.rules.block,
                sim::TelegraphKind::RedSparks => g.world.rules.bash,
                sim::TelegraphKind::GroundArea | sim::TelegraphKind::ConeArea => true,
            } =>
            {
                let mapped_kind = match kind {
                    sim::TelegraphKind::YellowSparks => viewer::ActionTelegraphKind::YellowSparks,
                    sim::TelegraphKind::RedSparks => viewer::ActionTelegraphKind::RedSparks,
                    sim::TelegraphKind::GroundArea => viewer::ActionTelegraphKind::GroundArea,
                    sim::TelegraphKind::ConeArea => viewer::ActionTelegraphKind::ConeArea,
                };
                let yaw = g
                    .world
                    .unit(by)
                    .map(|u| {
                        u.target
                            .and_then(|t| g.world.unit(t))
                            .map(|tgt| {
                                let to = |p: [i32; 3]| p.map(|v| v as f32);
                                targeting::face_yaw(to(u.position), to(tgt.position))
                            })
                            .unwrap_or_else(|| (u.facing_deg as f32).to_radians())
                    })
                    .unwrap_or(0.0);
                g.action_telegraphs
                    .retain(|t| !(t.by == by && t.ability == ability));
                g.action_telegraphs.push(viewer::ActionTelegraph {
                    by,
                    ability,
                    kind: mapped_kind,
                    center,
                    radius_cm,
                    started_ms: now,
                    until_ms: until,
                    yaw,
                });
            }
            Event::Suspicious { of, .. } if of == PLAYER => {
                g.action_suspicious_until = now.saturating_add(3_000);
            }
            Event::Resisted { on, .. } => {
                if let Some(u) = g.world.unit(on) {
                    let sound = driven::CombatSoundEvent::one_shot(
                        swtor_combat_data::combat_audio::DEFLECTION_CAST,
                        to_bevy(u.position),
                        0.45,
                    );
                    match held.iter_mut().find(|h| h.holds_event(at)) {
                        Some(h) => h.sounds.push(sound),
                        None => combat_sounds.0.push(sound),
                    }
                }
            }
            Event::CoverChanged { who, .. } | Event::StealthChanged { who, .. } => {
                // SWTOR's own slide sound plays when a class with the cover
                // ability takes cover (`viewer_fx`'s `cover_fx`).
                let slides = matches!(e, Event::CoverChanged { in_cover: true, .. });
                if let Some(u) = g.world.unit(who).filter(|u| !(slides && u.can_take_cover)) {
                    combat_sounds.0.push(driven::CombatSoundEvent::one_shot(
                        swtor_combat_data::combat_audio::ARMOR_FOLEY,
                        to_bevy(u.position),
                        0.35,
                    ));
                }
            }
            Event::Died { who } => {
                fx_stops.0.push((who, None));
                combat_sounds.0.push(driven::CombatSoundEvent::stop_loop(
                    who,
                    driven::LoopKind::SaberHum,
                ));
            }
            _ => {}
        }
        // Where a heal that was aimed at the ground was put.
        let mut healed_ground = None;
        // The combat result each hit shows, by the client's numbers: 1 hit,
        // 32 critical hit, 63 glancing hit (a shielded hit), 3 resisted,
        // and 30, 31, 53 and 62 for a miss, a parry, a deflection and a
        // dodge. A shielded hit counts as a glance, as the server emulator
        // reports it (inferred). A blocked hit counts as a plain hit.
        let cue = match *e {
            Event::Used { by, ability, .. } => {
                let self_only = g.world.ability(ability).is_some_and(|def| {
                    def.range == 0
                        && matches!(
                            def.target_rule,
                            sim::TargetRule::SelfOrNone | sim::TargetRule::Friendly
                        )
                });
                let aim = if by == PLAYER { aimed(ability) } else { None };
                let target = if self_only {
                    Some(by)
                } else if let Some((on, ground)) = heal_used_on(&g.world, at, aim) {
                    healed_ground = ground.map(to_bevy);
                    on
                } else if let Some((_, struck)) =
                    along.filter(|(a, _)| by == PLAYER && *a == ability)
                {
                    struck
                } else {
                    g.world.unit(by).and_then(|u| u.target)
                };
                Some((by, target, ability, false, None))
            }
            // Each later shot of a split attack starts the attack's scripts
            // again, as a use does.
            Event::Shot { by, ability, .. } => {
                let aimed_at = intents.iter().find_map(|(who, i)| match *i {
                    Intent::NextShot {
                        aim: Aim::Target(t),
                    } if *who == by => Some(t),
                    _ => None,
                });
                let target = match along.filter(|(a, _)| by == PLAYER && *a == ability) {
                    Some((_, struck)) => struck,
                    None => aimed_at.or_else(|| g.world.unit(by).and_then(|u| u.target)),
                };
                Some((by, target, ability, false, None))
            }
            Event::Hit {
                by,
                on,
                ability,
                critical,
                shielded,
                ..
            } => Some((
                by,
                Some(on),
                ability,
                true,
                Some(match (critical, shielded) {
                    (true, _) => 32,
                    (false, true) => 63,
                    (false, false) => 1,
                }),
            )),
            Event::Healed {
                by,
                on,
                ability,
                critical,
                ..
            } => Some((
                by,
                Some(on),
                ability,
                true,
                Some(if critical { 32 } else { 1 }),
            )),
            Event::Blocked {
                by, on, ability, ..
            } => Some((
                by,
                Some(on),
                ability,
                true,
                Some(blocked_result(&g.world, on, ability)),
            )),
            Event::Defended {
                by,
                on,
                ability,
                how,
            } => Some((by, Some(on), ability, true, Some(how.eff_result()))),
            Event::Resisted {
                by, on, ability, ..
            } => Some((by, Some(on), ability, true, Some(3))),
            // A shot that the target rolled away from is a blow of its burst
            // too, so the scripts must count it. A shot that hit nobody has no
            // target, and the scripts already sent its bolt.
            Event::Avoided {
                by,
                on,
                ability,
                why,
            } if ranged_attack(&g.world, ability) => {
                Some((by, Some(on), ability, true, Some(why.eff_result())))
            }
            Event::AuraApplied { who, by, aura, .. } => {
                let from = g
                    .world
                    .auras_on(who)
                    .find(|a| a.def.id == aura)
                    .map(|a| a.def.from)
                    .unwrap_or(aura);
                let already_hit = g.world.events.iter().any(|ev| match *ev {
                    Event::Hit {
                        by: b, on, ability, ..
                    }
                    | Event::Healed {
                        by: b, on, ability, ..
                    }
                    | Event::Blocked {
                        by: b, on, ability, ..
                    }
                    | Event::Defended {
                        by: b, on, ability, ..
                    }
                    | Event::Resisted {
                        by: b, on, ability, ..
                    } => b == by && on == who && ability == from,
                    _ => false,
                });
                if already_hit {
                    None
                } else {
                    Some((by, Some(who), from, true, Some(1)))
                }
            }
            _ => None,
        };
        if let Some((caster, target, ability, on_hit, result)) = cue {
            let is_ground_aoe = g.world.ability(ability).is_some_and(|def| {
                matches!(
                    def.target_rule,
                    sim::TargetRule::GroundAoE | sim::TargetRule::PersistentGround
                ) || matches!(def.aoe, sim::AoE::GroundCircle { .. })
            });
            let snap_to_floor = |mut pt: Vec3| -> Vec3 {
                if let Some(fy) = walk.collision.floor_y_near(bevy_to_area(pt), 3.0) {
                    pt.y = fy;
                }
                pt
            };
            let ground_pos = if let Some(place) = healed_ground {
                Some(snap_to_floor(place))
            } else if is_ground_aoe {
                if let Some(tid) = target
                    && let Some(tu) = g.world.unit(tid)
                {
                    Some(snap_to_floor(to_bevy(tu.position)))
                } else if caster == PLAYER {
                    g.world.unit(PLAYER).map(|u| {
                        let p = to_bevy(u.position);
                        let dist = if g.rig.pitch < -0.08 {
                            (2.4 / (-g.rig.pitch).tan()).clamp(3.0, 22.0)
                        } else {
                            10.0
                        };
                        let dir = Vec3::new(-g.rig.yaw.sin(), 0.0, -g.rig.yaw.cos());
                        snap_to_floor(Vec3::new(p.x + dir.x * dist, p.y, p.z + dir.z * dist))
                    })
                } else {
                    None
                }
            } else if caster == PLAYER
                && target.is_none()
                && let Some(shot) = g
                    .free_shot
                    .filter(|_| along.is_some_and(|(a, _)| a == ability))
            {
                Some(shot.point)
            } else if caster == PLAYER && target.is_none() {
                g.world.unit(PLAYER).map(|u| {
                    let p = to_bevy(u.position);
                    let dist = if g.rig.pitch < -0.08 {
                        (2.4 / (-g.rig.pitch).tan()).clamp(3.0, 22.0)
                    } else {
                        10.0
                    };
                    let dir = Vec3::new(-g.rig.yaw.sin(), 0.0, -g.rig.yaw.cos());
                    snap_to_floor(Vec3::new(p.x + dir.x * dist, p.y, p.z + dir.z * dist))
                })
            } else {
                None
            };
            let launches_on_landing = viewer_bodies::fx::ability_launches_on_landing(ability);
            let cue = viewer_bodies::fx::FxCue {
                caster,
                target,
                ability,
                on_hit,
                ground_pos,
                result,
                // A tick of an effect over time shows its impact and fires no
                // shot. Neither does an effect that a shooter gets from their
                // own attack.
                part: if match *e {
                    Event::Hit { periodic: true, .. } => {
                        ranged_attack(&g.world, ability) || launches_on_landing
                    }
                    Event::AuraApplied { who, by, .. } => who == by && launches_on_landing,
                    _ => false,
                } {
                    viewer_bodies::fx::HitPart::Effects
                } else {
                    viewer_bodies::fx::HitPart::Whole
                },
                blow: blows[at],
            };
            match held.iter_mut().find(|h| on_hit && h.holds_event(at)) {
                Some(h) => {
                    fx_cues.0.push(viewer_bodies::fx::FxCue {
                        part: viewer_bodies::fx::HitPart::Result,
                        ..cue
                    });
                    h.cues.push(viewer_bodies::fx::FxCue {
                        part: viewer_bodies::fx::HitPart::Effects,
                        ..cue
                    });
                }
                None => fx_cues.0.push(cue),
            }
        }
    }
    for h in held {
        held_hits.hold(now, h);
    }
    // The encounters whose last foe fell in this step, each counted once.
    let mut fell_now: std::collections::HashSet<EncounterKey> = Default::default();
    for e in g.world.events.clone() {
        if let Some(ref mut file) = g.combat_log_file {
            use std::io::Write;
            if let Some(log_line) = sim::combat_log::format_event(
                now,
                &e,
                |id| {
                    if id == PLAYER {
                        "Player".to_string()
                    } else {
                        g.foe_names
                            .get(&id)
                            .cloned()
                            .unwrap_or_else(|| format!("Unit#{}", id.0))
                    }
                },
                |a| name_of(a).to_string(),
            ) {
                let _ = writeln!(file, "{log_line}");
            }
        }
        let line = match e {
            Event::Used { ability, .. } => format!("used {}", name_of(ability)),
            Event::Refused { by, ability, why } => {
                if by == PLAYER {
                    viewer::ui_sound::request("play_gui_interface_error");
                }
                let loadouts = &input::options::LOADOUTS;
                let loadout_key = loadouts[g.menu.gameplay.loadout.min(loadouts.len() - 1)].0;
                let discipline = g.menu.gameplay.discipline_key();
                let resource = kit_of(loadout_key, discipline).resource;
                let reason = (openhero_state::hooks().refusal_message)(why, resource);
                hud::format_refusal_banner(&name_of(ability), reason)
            }
            Event::Hit {
                on,
                ability,
                amount,
                critical,
                shielded,
                ..
            } => format!(
                "{} hit #{} for {}{}{}",
                name_of(ability),
                on.0,
                amount / 100,
                if critical { " (critical)" } else { "" },
                if shielded { " (shielded)" } else { "" }
            ),
            Event::Healed {
                on,
                ability,
                amount,
                critical,
                ..
            } => format!(
                "{} healed #{} for {}{}",
                name_of(ability),
                on.0,
                amount / 100,
                if critical { " (critical)" } else { "" }
            ),
            Event::Defended { on, ability, .. } => {
                format!("{} defended by #{}", name_of(ability), on.0)
            }
            Event::Resisted { on, ability, .. } => {
                format!("{} resisted by #{}", name_of(ability), on.0)
            }
            Event::CastBroken { by, ability } => {
                format!("#{} {} broken off", by.0, name_of(ability))
            }
            Event::BlockBuilt { who, amount } => {
                format!("#{} built {} by blocking", who.0, amount / 100)
            }
            Event::Whiffed { ability, .. } => format!("{} hit nothing", name_of(ability)),
            Event::Hook { by, event, .. } => format!("#{} runs script event {event}", by.0),
            Event::Blocked {
                on,
                ability,
                amount,
                ..
            } => {
                format!(
                    "#{} BLOCKED {} ({} got through)",
                    on.0,
                    name_of(ability),
                    amount / 100
                )
            }
            Event::Staggered { who, .. } => format!("#{} STAGGERED", who.0),
            Event::Stunned {
                who,
                ability,
                until,
                ..
            } => format!(
                "#{} STUNNED by {} for {:.1} s",
                who.0,
                name_of(ability),
                until.saturating_sub(now) as f32 / 1000.0
            ),
            Event::Silenced {
                who,
                ability,
                until,
                ..
            } => format!(
                "#{} SILENCED by {} for {:.1} s",
                who.0,
                name_of(ability),
                until.saturating_sub(now) as f32 / 1000.0
            ),
            Event::KnockedDown {
                who,
                ability,
                until,
                ..
            } => format!(
                "#{} KNOCKED DOWN by {} for {:.1} s",
                who.0,
                name_of(ability),
                until.saturating_sub(now) as f32 / 1000.0
            ),
            Event::Guarded {
                who,
                ability,
                until,
            } => format!(
                "#{} raised {} for {:.1} s",
                who.0,
                name_of(ability),
                until.saturating_sub(now) as f32 / 1000.0
            ),
            Event::Taunted { who, ability, .. } => {
                format!("#{} TAUNTED by {}", who.0, name_of(ability))
            }
            Event::ThreatHeld {
                who,
                on,
                by,
                held_threat,
                by_threat,
            } => format!(
                "#{} stays on #{} ({held_threat}) over #{} ({by_threat})",
                who.0, on.0, by.0
            ),
            Event::ThreatSwitch {
                who,
                from,
                to,
                from_threat,
                to_threat,
                taunted,
            } => format!(
                "#{} turns from #{} ({from_threat}) to #{} ({to_threat}){}",
                who.0,
                from.0,
                to.0,
                if taunted { ", taunted" } else { "" }
            ),
            Event::StealthChanged { who, stealthed } => format!(
                "#{} {}",
                who.0,
                if stealthed {
                    "entered stealth"
                } else {
                    "exited stealth"
                }
            ),
            Event::CoverChanged { who, in_cover } => format!(
                "#{} {}",
                who.0,
                if in_cover { "took cover" } else { "left cover" }
            ),
            Event::Suspicious { who, of } => format!("#{} grew suspicious of #{}", who.0, of.0),
            Event::Perceived { who, target } => format!("#{} perceived #{}", who.0, target.0),
            Event::LeftCombat { who } => format!("#{} left combat", who.0),
            Event::Leashed { who, hp, max_hp } => {
                format!(
                    "#{} gave up the chase at {}/{} health",
                    who.0,
                    hp / 100,
                    max_hp / 100
                )
            }
            Event::ReturnedHome { who, hp, max_hp } => format!(
                "#{} back home: {}/{} health, healed to {}",
                who.0,
                hp / 100,
                max_hp / 100,
                max_hp / 100
            ),
            Event::AuraApplied {
                who, aura, stacks, ..
            } => format!("#{} gains {} ({stacks})", who.0, name_of(aura)),
            Event::AuraRemoved { who, aura } => format!("#{} loses {}", who.0, name_of(aura)),
            Event::ResolveFull { who, .. } => format!("#{} resolve full: immune", who.0),
            Event::LevelUp { who, level } => format!("#{} reached level {level}", who.0),
            Event::Telegraph {
                by,
                ability,
                kind,
                center,
                radius_cm,
                until,
            } => format!(
                "#{} telegraphs {:?} {} at [{}, {}] radius {} for {:.1} s",
                by.0,
                kind,
                name_of(ability),
                center[0],
                center[1],
                radius_cm,
                until.saturating_sub(now) as f32 / 1000.0
            ),
            Event::Avoided { on, ability, .. } => {
                format!("#{} DODGED {}", on.0, name_of(ability))
            }
            Event::GuardBroken { who, .. } => format!("#{} GUARD BROKEN", who.0),
            Event::Dodged { who, .. } => format!("#{} roll dodged", who.0),
            Event::Bashed {
                by,
                on,
                interrupted,
            } => format!(
                "#{} BASHED #{}{}",
                by.0,
                on.0,
                if interrupted { " (INTERRUPTED)" } else { "" }
            ),
            Event::BrokeFree { who, .. } => format!("#{} BROKE FREE", who.0),
            Event::OffBalance { who, until, .. } => format!(
                "#{} OFF-BALANCE for {:.1} s",
                who.0,
                until.saturating_sub(now) as f32 / 1000.0
            ),
            Event::ManeuverNotReady { who, what } => format!("#{} {what:?} not ready", who.0),
            Event::Headshot { by, on } => format!("#{} headshot on #{}", by.0, on.0),
            Event::Swing { by, ability } => {
                format!("#{} next swing of {}", by.0, name_of(ability))
            }
            Event::Shot {
                by,
                ability,
                number,
            } => format!("#{} shot {} of {}", by.0, number + 1, name_of(ability)),
            Event::HeavyImpact {
                by,
                on,
                full,
                off_balance_exploit,
                ..
            } => format!(
                "#{} {} heavy impact on #{}{}",
                by.0,
                if full { "full" } else { "medium" },
                on.0,
                if off_balance_exploit {
                    " (OFF-BALANCE EXPLOIT)"
                } else {
                    ""
                }
            ),
            Event::Slowed {
                who,
                ability,
                percent,
                until,
                ..
            } => format!(
                "#{} SLOWED to {percent}% by {} for {:.1} s",
                who.0,
                name_of(ability),
                until.saturating_sub(now) as f32 / 1000.0
            ),
            Event::Interrupted { who, ability, .. } => {
                format!("#{} INTERRUPTED: {} locked out", who.0, name_of(ability))
            }
            Event::Died { who } => {
                let world_mob = g.foe_respawns.get(&who).copied().unwrap_or(false);
                if who == PLAYER {
                    // The player's defeat is the fight ending: a countdown
                    // and the way in, rather than the practice respawn.
                    g.defeat = Some(sim::defeat::Defeat::start(PLAYER, now, g.return_to));
                } else {
                    let fall = match ledger.as_deref_mut() {
                        Some(ledger) if area_play.is_some() => {
                            let group = g
                                .world
                                .unit(who)
                                .and_then(|u| u.brain.as_ref())
                                .and_then(|b| b.aggro_group);
                            if let Some(group) = group {
                                ledger.note_fall(group, now);
                            }
                            ledger.fell(who, world_mob)
                        }
                        _ => Fall::Encounter(None),
                    };
                    let delay = match fall {
                        Fall::Refill(ms) => Some(ms),
                        Fall::Encounter(authored) => {
                            respawn_delay_ms(area_play.is_some(), world_mob, authored)
                        }
                    };
                    if let Some(delay) = delay {
                        g.respawn.push((who, now + delay));
                    }
                    g.foe_died_at.insert(who, now);
                }
                if g.soft.current == Some(who) {
                    g.soft.current = None;
                    g.soft.locked = false;
                }
                let tagged =
                    who == PLAYER || g.world.unit(who).is_some_and(|u| u.engaged_by_player);
                if who != PLAYER && tagged {
                    (openhero_state::hooks().grant_for_kill)(g, &mut index, who);
                }
                // A mission can also name someone who must not die, such as an
                // ally the player never fought.
                if who != PLAYER && !tagged {
                    fail_missions_for_death(
                        g,
                        &mut index,
                        pending_npcs
                            .as_deref()
                            .map_or(&[], |p| p.pending.as_slice()),
                        pending_enemies.as_deref(),
                        ledger.as_deref(),
                        who,
                    );
                }
                // A foe that a mission names advances the player's log.
                if who != PLAYER
                    && tagged
                    && let Some(record) = g.foe_records.get(&who).cloned()
                {
                    // A task can name the foe's encounter rather than its
                    // record (Dark Temptations' ambush names
                    // `enc.….scout_chief_moorint`).
                    let encounter = g.foe_spawners.get(&who).and_then(|(_, e)| e.clone());
                    // The encounter counts once, when the last of it falls:
                    // "Defeat Flesh Raider Ravagers" is one group of four,
                    // and "Groups of Ugnaughts Defeated" counts groups.
                    let name = match (encounter, index.missions()) {
                        (Some(e), Some(m))
                            if m.kills(&record).is_empty() && !m.kills(&e).is_empty() =>
                        {
                            let unit = g.world.unit(who);
                            let group =
                                unit.and_then(|u| u.brain.as_ref().and_then(|b| b.aggro_group));
                            let key = encounter_key_for(unit, &g.foe_spawners, who);
                            let over =
                                !encounter_still_stands(
                                    g,
                                    pending_npcs
                                        .as_deref()
                                        .map_or(&[], |p| p.pending.as_slice()),
                                    pending_enemies.as_deref(),
                                    who,
                                    Some(&e),
                                    group,
                                ) && !encounter_refills(g, ledger.as_deref(), Some(&e), group);
                            (over && key.is_none_or(|k| fell_now.insert(k))).then_some(e)
                        }
                        _ => Some(record),
                    };
                    if let Some(name) = name {
                        let group = name.starts_with("enc.") && !world_mob;
                        tick_missions(
                            g,
                            &name,
                            false,
                            &mut index,
                            shared_install.as_deref().map(|s| &s.0),
                            shared_catalog.as_deref().map(|c| &c.0),
                        );
                        // Those still kept out of the world count here: the
                        // next wave of a fight waits there.
                        if group && let Some(missions) = index.loaded() {
                            let mut log = std::mem::take(&mut g.world.quests);
                            let changes = missions.record_none_left(&mut log, &name, |encounter| {
                                encounter_has_remaining_members(
                                    g,
                                    pending_npcs
                                        .as_deref()
                                        .map_or(&[], |p| p.pending.as_slice()),
                                    pending_enemies.as_deref(),
                                    who,
                                    Some(encounter),
                                    None,
                                ) || encounter_refills(g, ledger.as_deref(), Some(encounter), None)
                            });
                            g.world.quests = log;
                            if !changes.is_empty() {
                                info!("missions: nobody left of {name}");
                                report_mission_changes(g, missions, changes);
                                (openhero_state::hooks().save_quests)(g);
                            }
                        }
                    }
                }
                if who == PLAYER {
                    "you were defeated".to_string()
                } else {
                    format!("#{} defeated", who.0)
                }
            }
        };
        g.log.push(line);
    }
    // A defeated player chooses in SWTOR's revive window (its buttons send
    // `cmdRevivePlayer`): the nearest medical center, or reviving where they
    // fell. The window waits until one is chosen. Without the Flash HUD the
    // viewer's own panel takes Enter or Space and H; test scripts press
    // them too.
    {
        let flash_window = g.flash_hud;
        let pressed =
            |key: KeyCode| (!flash_window && keys.just_pressed(key)) || scripted_press(key);
        let returns =
            crate::script_requests::take_return().then_some(sim::defeat::Choice::MedicalCenter);
        let chosen = returns.or_else(|| g.revive_choice.take());
        let choice = chosen.or(if pressed(KeyCode::KeyH) {
            Some(sim::defeat::Choice::Here)
        } else if pressed(KeyCode::Space) || pressed(KeyCode::Enter) {
            Some(sim::defeat::Choice::MedicalCenter)
        } else {
            None
        });
        if let Some(d) = g.defeat.as_mut()
            && let Some(fell_at) = g.world.unit(d.who).map(|u| u.position)
            && let Some(center) = sim::defeat::nearest_medical_center(&g.med_centers, fell_at)
        {
            d.return_to = center;
        }
        if sim::defeat::tick_choice(&mut g.world, &mut g.defeat, choice) {
            // The walk already followed the sim this tick, so the capsule
            // goes to the way back here, or the next tick would pull the
            // player back to where they fell.
            if let Some(at) = g.world.unit(PLAYER).map(|u| u.position) {
                walk.motion = viewer::collision::Motion {
                    feet: bevy_to_area(to_bevy(at)),
                    ..Default::default()
                };
            }
            g.log.push(match choice {
                Some(sim::defeat::Choice::Here) => "you revived where you fell".to_string(),
                _ => "you came back at the medical center".to_string(),
            });
            g.repeat.release();
            g.queued.clear();
            g.tactical.reset();
        }
    }
    if let Some(q) = fx_sounds.as_deref_mut() {
        emit_enemy_combat_barks(&g.world, &mut engaged_barks, q);
    }
    // Dispatch Hydra spawn, idle, combat, damage, death, ability-hook, and encounter lifecycle hooks.
    if let (Some(install), Some(catalog)) = (shared_install.as_deref(), shared_catalog.as_deref()) {
        greet_units(g, &mut hydra_state, &install.0, &catalog.0, area_id);
        if g.world.now >= hydra_state.next_look {
            hydra_state.next_look = g.world.now + LOOK_FOR_ARRIVALS_MS;
            greet_arrivals(g, area_id);
        }

        let hit_by_player: std::collections::HashSet<EntityId> = g
            .world
            .events
            .iter()
            .filter_map(|e| match *e {
                Event::Hit { by, on, amount, .. } if by == PLAYER && amount > 0 => Some(on),
                _ => None,
            })
            .collect();
        let newly_engaged: Vec<(EntityId, Option<EncounterKey>)> = g
            .world
            .units
            .iter()
            .filter(|u| {
                u.id != PLAYER
                    && u.alive()
                    && (u.target.is_some()
                        || u.in_combat
                        || u.engaged_by_player
                        || hit_by_player.contains(&u.id))
            })
            .map(|u| (u.id, encounter_key_for(Some(u), &g.foe_spawners, u.id)))
            .collect();
        for (who, enc_key) in newly_engaged {
            if hydra_state.engaged_units.insert(who) {
                note_fighting(g, who);
                let self_name = script_name_of(g, who);
                let idle_ctx = actor_context_for_unit(g, who, self_name.as_deref());
                let combat_ctx = actor_context_for_unit(g, who, Some("player"));
                for script in unit_hydra_scripts(&install.0, &catalog.0, g, who) {
                    // Spec §4.2: `On Exit Idle` fires immediately before `On Enter Combat`.
                    viewer_area::hydra_runner::enqueue_event(
                        &script,
                        "On Exit Idle",
                        area_id,
                        false,
                        idle_ctx.clone(),
                    );
                    viewer_area::hydra_runner::enqueue_event(
                        &script,
                        "On Enter Combat",
                        area_id,
                        false,
                        combat_ctx.clone(),
                    );
                }
                if let Some(key) = enc_key
                    && hydra_state.engaged_encounters.insert(key.clone())
                {
                    hydra_state.cleared_encounters.remove(&key);
                    if let Some(enc_fqn) = g.foe_spawners.get(&who).and_then(|(_, e)| e.as_deref())
                    {
                        viewer_area::hydra_runner::set_encounter_cleared(enc_fqn, false);
                    }
                    if let Some(enc_script) = encounter_hydra_script(&install.0, &catalog.0, g, who)
                    {
                        let enc_name = g.foe_spawners.get(&who).and_then(|(_, e)| e.clone());
                        let enc_ctx = viewer_area::hydra_runner::ActorContext {
                            self_actor: enc_name.clone(),
                            object_self: enc_name,
                            instigator: Some("player".to_string()),
                            phase_owner: Some("player".to_string()),
                            self_pos: g.world.unit(who).map(|u| to_bevy(u.position).to_array()),
                            ..Default::default()
                        };
                        viewer_area::hydra_runner::enqueue_event(
                            &enc_script,
                            "On Encounter Aggro",
                            area_id,
                            false,
                            enc_ctx,
                        );
                    }
                }
            }
        }
        let pending_slice = pending_npcs
            .as_deref()
            .map(|p| p.pending.as_slice())
            .unwrap_or(&[]);
        let has_left_combat = |who: EntityId| {
            g.world
                .events
                .iter()
                .any(|ev| matches!(ev, Event::LeftCombat { who: w } if *w == who))
        };
        for e in &g.world.events {
            match *e {
                Event::Perceived { who, target } if who != PLAYER => {
                    let instigator = script_name_of(g, target);
                    let ctx = actor_context_for_unit(g, who, instigator.as_deref());
                    for script in unit_hydra_scripts(&install.0, &catalog.0, g, who) {
                        viewer_area::hydra_runner::enqueue_event(
                            &script,
                            "On Perceive",
                            area_id,
                            false,
                            ctx.clone(),
                        );
                    }
                }
                Event::Hit {
                    by,
                    on,
                    ability,
                    amount,
                    ..
                } => {
                    if on != PLAYER && amount > 0 && g.world.unit(on).is_some_and(|u| u.alive()) {
                        let instigator = script_name_of(g, by);
                        let ctx = actor_context_for_unit(g, on, instigator.as_deref());
                        for script in unit_hydra_scripts(&install.0, &catalog.0, g, on) {
                            viewer_area::hydra_runner::enqueue_event(
                                &script,
                                "On Damaged",
                                area_id,
                                false,
                                ctx.clone(),
                            );
                        }
                        if let Some(enc_script) =
                            encounter_hydra_script(&install.0, &catalog.0, g, on)
                        {
                            viewer_area::hydra_runner::enqueue_event(
                                &enc_script,
                                "On Damaged",
                                area_id,
                                false,
                                ctx,
                            );
                        }
                    }
                    // Ability `Execute Hydra Hook` trigger on hit.
                    let abl_fqn = crate::armory::name_of(ability);
                    if abl_fqn.starts_with("abl.")
                        && let Some((script, hook)) =
                            ability_hydra_hook(&install.0, &catalog.0, &abl_fqn)
                    {
                        let target_name = script_name_of(g, on);
                        let caster_name = script_name_of(g, by);
                        let ctx = viewer_area::hydra_runner::ActorContext {
                            self_actor: caster_name.clone(),
                            instigator: caster_name,
                            effect_target: target_name,
                            phase_owner: Some("player".to_string()),
                            ..Default::default()
                        };
                        viewer_area::hydra_runner::enqueue_event(
                            &script, &hook, area_id, false, ctx,
                        );
                    }
                }
                // An enemy's effect runs a script's event: the script its
                // record names, or the target's own.
                Event::Hook {
                    by,
                    on,
                    script,
                    ref event,
                    on_target,
                } if by != PLAYER => {
                    let mut scripts: Vec<String> = script
                        .and_then(|id| {
                            catalog.0.name_by_id(&install.0, id).or_else(|| {
                                catalog
                                    .0
                                    .fields_and_name_by_id(&install.0, id)
                                    .ok()
                                    .map(|(name, _)| name)
                            })
                        })
                        .into_iter()
                        .collect();
                    if on_target && on != PLAYER {
                        scripts.extend(unit_hydra_scripts(&install.0, &catalog.0, g, on));
                    }
                    let event = format!("On Custom:{event}");
                    let owner = scripts.into_iter().find(|name| {
                        viewer_area::hydra_runner::script_named(&install.0, &catalog.0, name)
                            .is_some_and(|s| s.event_named(&event).is_some())
                    });
                    if let Some(script) = owner {
                        let (actor, caster) =
                            (if on_target { on } else { by }, script_name_of(g, by));
                        let ctx = viewer_area::hydra_runner::ActorContext {
                            instigator: caster,
                            effect_target: script_name_of(g, on),
                            ..if actor == PLAYER {
                                viewer_area::hydra_runner::ActorContext {
                                    self_actor: Some("player".to_string()),
                                    phase_owner: Some("player".to_string()),
                                    ..Default::default()
                                }
                            } else {
                                actor_context_for_unit(g, actor, None)
                            }
                        };
                        viewer_area::hydra_runner::enqueue_event(
                            &script, &event, area_id, false, ctx,
                        );
                    }
                }
                Event::Died { who } if who != PLAYER => {
                    hydra_state.engaged_units.remove(&who);
                    viewer_area::hydra_runner::actors::stop_fighting(who.0);
                    if let Some((name, _)) = owners::owner_of_unit(who) {
                        viewer_area::hydra_runner::cancel_actor_timers(&name);
                        owners::falls(&name);
                    }
                    if let Some((spn, _)) = g.foe_spawners.get(&who) {
                        viewer_area::hydra_runner::cancel_actor_timers(spn);
                    }
                    if let Some(rec) = g.foe_records.get(&who) {
                        viewer_area::hydra_runner::cancel_actor_timers(rec);
                    }
                    let ctx = actor_context_for_unit(g, who, Some("player"));
                    for script in unit_hydra_scripts(&install.0, &catalog.0, g, who) {
                        viewer_area::hydra_runner::enqueue_event(
                            &script,
                            "On Death",
                            area_id,
                            false,
                            ctx.clone(),
                        );
                    }
                    let enc_script = encounter_hydra_script(&install.0, &catalog.0, g, who);
                    if let Some(ref script) = enc_script {
                        viewer_area::hydra_runner::enqueue_event(
                            script,
                            "On Death",
                            area_id,
                            false,
                            ctx.clone(),
                        );
                    }
                    let unit = g.world.unit(who);
                    let aggro_group =
                        unit.and_then(|u| u.brain.as_ref().and_then(|b| b.aggro_group));
                    let enc_fqn = g.foe_spawners.get(&who).and_then(|(_, enc)| enc.as_deref());
                    if let Some(key) = encounter_key_for(unit, &g.foe_spawners, who)
                        && !encounter_has_remaining_members(
                            g,
                            pending_slice,
                            pending_enemies.as_deref(),
                            who,
                            enc_fqn,
                            aggro_group,
                        )
                        && !encounter_refills(g, ledger.as_deref(), enc_fqn, aggro_group)
                    {
                        hydra_state.engaged_encounters.remove(&key);
                        if hydra_state.cleared_encounters.insert(key) {
                            if let Some(fqn) = enc_fqn {
                                viewer_area::hydra_runner::set_encounter_cleared(fqn, true);
                            }
                            if let Some(script) = enc_script {
                                viewer_area::hydra_runner::enqueue_event(
                                    &script,
                                    "On Encounter Cleared",
                                    area_id,
                                    false,
                                    ctx,
                                );
                            }
                        }
                    }
                }
                Event::LeftCombat { who } if who != PLAYER => {
                    let alive = g.world.unit(who).is_some_and(|u| u.alive());
                    viewer_area::hydra_runner::actors::stop_fighting(who.0);
                    if hydra_state.engaged_units.remove(&who) && alive {
                        let ctx = actor_context_for_unit(g, who, Some("player"));
                        for script in unit_hydra_scripts(&install.0, &catalog.0, g, who) {
                            // Spec §4.2: `On Exit Combat`, then `On Survive Combat`, then `On Enter Idle`.
                            viewer_area::hydra_runner::enqueue_event(
                                &script,
                                "On Exit Combat",
                                area_id,
                                false,
                                ctx.clone(),
                            );
                            viewer_area::hydra_runner::enqueue_event(
                                &script,
                                "On Survive Combat",
                                area_id,
                                false,
                                ctx.clone(),
                            );
                            viewer_area::hydra_runner::enqueue_event(
                                &script,
                                "On Enter Idle",
                                area_id,
                                false,
                                ctx.clone(),
                            );
                        }
                    }
                }
                Event::Leashed { who, .. } if who != PLAYER => {
                    let alive = g.world.unit(who).is_some_and(|u| u.alive());
                    viewer_area::hydra_runner::actors::stop_fighting(who.0);
                    if !has_left_combat(who) && hydra_state.engaged_units.remove(&who) && alive {
                        let ctx = actor_context_for_unit(g, who, Some("player"));
                        for script in unit_hydra_scripts(&install.0, &catalog.0, g, who) {
                            viewer_area::hydra_runner::enqueue_event(
                                &script,
                                "On Exit Combat",
                                area_id,
                                false,
                                ctx.clone(),
                            );
                            viewer_area::hydra_runner::enqueue_event(
                                &script,
                                "On Survive Combat",
                                area_id,
                                false,
                                ctx.clone(),
                            );
                            viewer_area::hydra_runner::enqueue_event(
                                &script,
                                "On Enter Idle",
                                area_id,
                                false,
                                ctx.clone(),
                            );
                        }
                    }
                    let unit = g.world.unit(who);
                    let aggro_group =
                        unit.and_then(|u| u.brain.as_ref().and_then(|b| b.aggro_group));
                    let enc_fqn = g.foe_spawners.get(&who).and_then(|(_, enc)| enc.as_deref());
                    if let Some(key) = encounter_key_for(unit, &g.foe_spawners, who)
                        && hydra_state.engaged_encounters.contains(&key)
                    {
                        let any_still_fighting = g.world.units.iter().any(|u| {
                            u.id != who
                                && u.alive()
                                && unit_matches_encounter(g, u, enc_fqn, aggro_group)
                                && (u.target.is_some() || u.in_combat)
                        });
                        if !any_still_fighting {
                            hydra_state.engaged_encounters.remove(&key);
                            if let Some(script) =
                                encounter_hydra_script(&install.0, &catalog.0, g, who)
                            {
                                let ctx = actor_context_for_unit(g, who, Some("player"));
                                viewer_area::hydra_runner::enqueue_event(
                                    &script,
                                    "On Encounter Leashed",
                                    area_id,
                                    false,
                                    ctx,
                                );
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    let keep = g.log.len().saturating_sub(6);
    g.log.drain(..keep);
    let revived = revive_due(
        &mut g.world,
        &g.phased_units,
        &mut g.respawn,
        &mut g.foe_died_at,
        now,
    );
    for who in revived {
        // The body goes home with its unit, before anything draws it.
        if let (Some(fw), Some(unit)) = (walk.foes.get_mut(&who), g.world.unit(who)) {
            place_foe_body(fw, unit);
        }
        if let Some(ledger) = ledger.as_deref_mut() {
            ledger.revived(who);
        }
        hydra_state.spawned_units.remove(&who);
        if let Some(key) = encounter_key_for(g.world.unit(who), &g.foe_spawners, who) {
            hydra_state.cleared_encounters.remove(&key);
        }
        if let Some(enc_fqn) = g.foe_spawners.get(&who).and_then(|(_, e)| e.as_deref()) {
            viewer_area::hydra_runner::set_encounter_cleared(enc_fqn, false);
        }
    }
}

/// Resolves an optional Hydra actor name to a combat [`EntityId`] and Bevy position.
fn push_enemy_bark(
    fx_sounds: &mut viewer_bodies::fx::FxSoundQueue,
    who: EntityId,
    pos: Vec3,
    event: &str,
) {
    fx_sounds.0.push(viewer_bodies::fx::AttenuatedSoundEvent {
        start_event: event.to_string(),
        stop_event: String::new(),
        gain: 0.9,
        fade_in: 0.0,
        fade_out: 0.0,
        is_3d: true,
        world_pos: Some(pos),
        source_entity: Some(who),
        min_distance: 8.0,
        max_distance: 45.0,
        cutoff_distance: 55.0,
        volume_outside_cones: 1.0,
        delay: 0.0,
        always_play: false,
        owner: None,
    });
}

fn emit_enemy_combat_barks(
    world: &sim::World,
    engaged_barks: &mut std::collections::HashSet<EntityId>,
    fx_sounds: &mut viewer_bodies::fx::FxSoundQueue,
) {
    for u in &world.units {
        if u.id == PLAYER {
            continue;
        }
        let engaged = u.alive() && (u.in_combat || u.target.is_some() || u.engaged_by_player);
        if engaged {
            if engaged_barks.insert(u.id) {
                push_enemy_bark(fx_sounds, u.id, to_bevy(u.position), "Play_voc_AttackAggro");
            }
        } else {
            engaged_barks.remove(&u.id);
        }
    }
    for e in &world.events {
        match *e {
            Event::Hit {
                on,
                amount,
                critical,
                ..
            } if on != PLAYER && amount > 0 => {
                if let Some(u) = world.unit(on)
                    && u.alive()
                {
                    let evt = if critical {
                        "Play_voc_PainCritical"
                    } else if amount * 5 >= u.max_hp {
                        "Play_voc_PainNormal"
                    } else {
                        "Play_voc_PainLight"
                    };
                    push_enemy_bark(fx_sounds, on, to_bevy(u.position), evt);
                }
            }
            Event::Died { who } if who != PLAYER => {
                if let Some(u) = world.unit(who) {
                    push_enemy_bark(fx_sounds, who, to_bevy(u.position), "Play_voc_DeathMedium");
                }
            }
            _ => {}
        }
    }
}

/// Advances `plcDespawnTime` and `plcDisableTime` timers on used placeables
/// and bumps `PhaseState::dirty_epoch` when a placeable respawns or re-enables.
pub fn tick_placeable_timers(
    game: Res<Game>,
    mut phase_state: Option<ResMut<openhero_state::phases::PhaseState>>,
) {
    let Some(ps) = phase_state.as_deref_mut() else {
        return;
    };
    if ps.0.despawned_placeables.is_empty() {
        return;
    }
    let now_ms = game.world.now;
    let before = ps.0.despawned_placeables.len();
    ps.0.despawned_placeables.retain(|_, timer| match *timer {
        swtor_story::phases::PlaceableTimer::Despawn {
            respawn_at_ms: Some(at),
            ..
        } => now_ms < at,
        swtor_story::phases::PlaceableTimer::Disable {
            reenable_at_ms: Some(at),
        } => now_ms < at,
        _ => true,
    });
    if ps.0.despawned_placeables.len() != before {
        ps.0.dirty_epoch = ps.0.dirty_epoch.saturating_add(1);
    }
}

/// Brings back every defeated foe whose time has come, at full health at its
/// post; the others stay down. A foe among the `phased` ones is out of the
/// world, and comes back once it is in the world again. Returns the entity
/// ids revived.
pub fn revive_due(
    world: &mut sim::World,
    phased: &[sim::Unit],
    respawn: &mut Vec<(EntityId, u64)>,
    died_at: &mut std::collections::HashMap<EntityId, u64>,
    now: u64,
) -> Vec<EntityId> {
    let waits = |who: EntityId, at: u64| at > now || phased.iter().any(|u| u.id == who);
    let due: Vec<EntityId> = respawn
        .iter()
        .filter(|(who, at)| !waits(*who, *at))
        .map(|(w, _)| *w)
        .collect();
    respawn.retain(|(who, at)| waits(*who, *at));
    let mut revived = Vec::new();
    for who in due {
        died_at.remove(&who);
        if world.unit(who).is_some() {
            world.reset_unit_for_respawn(who);
            revived.push(who);
        }
    }
    revived
}

#[allow(clippy::too_many_arguments)]
pub fn sync(
    mut game: ResMut<Game>,
    time: Res<Time>,
    walk: Res<Walk>,
    cutscene: Res<CutsceneState>,
    creating: Option<Res<openhero_state::CreatorCameraSnapshot>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut bodies: Query<
        (
            Entity,
            &Body,
            &Tint,
            &mut Transform,
            &mut Visibility,
            Option<&AnimatedBody>,
            Option<&SkinnedBody>,
            Option<&viewer_bodies::AreaNpc>,
        ),
        Without<MainCamera>,
    >,
    mut camera: Query<&mut Transform, (With<MainCamera>, Without<Body>, Without<TargetMarker>)>,
    mut projection: Query<&mut Projection, With<MainCamera>>,
    mut marker: Query<
        (&mut Transform, &mut Visibility),
        (
            With<TargetMarker>,
            Without<Body>,
            Without<MainCamera>,
            Without<PlaceableMarker>,
        ),
    >,
    mut placeable_markers: Query<
        &mut Visibility,
        (With<PlaceableMarker>, Without<Body>, Without<TargetMarker>),
    >,
    mut door_visuals: Query<
        (
            &viewer_area::area_stream::DynamicPlaceableVisual,
            &mut Visibility,
        ),
        (
            Without<Body>,
            Without<TargetMarker>,
            Without<PlaceableMarker>,
        ),
    >,
    mut unseen: crate::unseen::UnseenCheck,
    (mut own_eyes, own_seat): (Local<OwnEyes>, Option<Res<OwnSeat>>),
    joints: Query<&Transform, (Without<Body>, Without<MainCamera>, Without<TargetMarker>)>,
) {
    let g = &mut *game;
    let dt = time.delta_secs();
    ease_aim_zoom(g, &walk, dt);
    let recover = g.weapon_feel.values().bloom_recover_per_sec;
    g.reticle_bloom = (g.reticle_bloom - recover * dt).max(0.0);
    g.action_reticle_pulse = (g.action_reticle_pulse - dt * 5.0).max(0.0);
    g.action_hitstop_secs = (g.action_hitstop_secs - dt).max(0.0);
    if g.action_camera_shake > 0.001 {
        g.action_camera_shake *= (-dt * 18.0).exp();
        g.action_camera_shake_phase += dt * 42.0;
    } else {
        g.action_camera_shake = 0.0;
    }
    let moving = g.movement != (0.0, 0.0);
    let in_combat = g.world.in_combat(PLAYER);
    if in_combat {
        g.action_weapon_drawn = true;
    }
    let guards = g.world.unit(PLAYER).is_some_and(|u| u.blocking || u.aiming);
    /// How fast the body turns to a target or to cover, in radians a second.
    const TURN_RATE: f32 = 14.0;
    let acts = g.talk.is_none() && !g.creating;
    if let Some(yaw) = cover_yaw(g).filter(|_| acts) {
        g.action_soft_aim_yaw = None;
        g.facing = turn_toward(g.facing, yaw, TURN_RATE * dt);
    } else if acts && !g.steered {
        if g.rig.mode == Mode::Action {
            let follows = g.rig.character_follows_ex(play::camera::FollowState {
                moving,
                in_combat,
                weapon_drawn: g.action_weapon_drawn,
                free_orbit_ooc: g.menu.gameplay.action_free_orbit_ooc,
                combat_action: guards || g.repeat.is_held() || g.attack_charge.is_charging(),
            });
            if let Some(target_yaw) = g.action_soft_aim_yaw {
                // Smooth soft-aim assist toward target without jerking camera yaw.
                use std::f32::consts::{PI, TAU};
                let delta = (target_yaw - g.facing + PI).rem_euclid(TAU) - PI;
                if delta.abs() <= 0.03 {
                    g.facing = target_yaw;
                    g.action_soft_aim_yaw = None;
                } else {
                    g.facing = turn_toward(g.facing, target_yaw, TURN_RATE * dt);
                }
            } else if follows || g.rig.in_head() {
                g.facing = g.rig.yaw;
            } else if moving {
                g.facing = g.movement.0.atan2(g.movement.1);
            }
        } else if g.rig.in_head() {
            g.facing = g.rig.yaw;
        } else if moving {
            g.facing = g.movement.0.atan2(g.movement.1);
        }
    }
    update_body_yaw(g, dt);
    let feet = walk.seen_feet(&g.world).unwrap_or(Vec3::ZERO);
    // A conversation films itself from its cutscene director's camera shot
    // (or the older stage fallback when no director shot exists), and the
    // player's camera takes over again when it closes.
    let director_shot = g
        .talk
        .as_ref()
        .and_then(|t| t.director.as_ref())
        .and_then(|d| d.shot);
    let legacy_shot = g.talk.as_ref().and_then(|t| {
        let (shot, started) = t.shot.as_ref()?;
        Some(shot.pose_at(time.elapsed_secs() - started))
    });
    // The creator films the character from in front, so the body is never
    // hidden for first person while it is open.
    let filming =
        director_shot.is_some() || legacy_shot.is_some() || g.talk.is_some() || creating.is_some();
    // Character select uses the same camera with a lens of its own.
    let lens = (openhero_state::hooks().charselect_lens)();
    let plays = !filming && lens <= 1.0 && g.world.unit(PLAYER).is_some_and(|u| u.alive());
    g.rig
        .go_into_head(g.menu.gameplay.first_person && plays, dt);
    // The bodies get their new pose after this, so the eyes are where they were
    // in the picture before.
    let own_pose = bodies
        .iter()
        .filter(|body| g.rig.into_head > 0.0 && body.1.0 == PLAYER)
        .find_map(|(_, _, _, at, _, _, body, _)| {
            let mut pose =
                own_body::own_pose(body?, at.scale, |joint| joints.get(joint).ok().copied())?;
            pose.seat = own_seat.as_ref().and_then(|seat| seat.0);
            pose.feet = feet;
            Some(pose)
        });
    let bob = g.menu.gameplay.first_person_bob;
    let own_shift = own_eyes.step(&mut g.rig, own_pose.as_ref(), g.body_yaw, bob, dt);
    // Restored to unsmoothed `camera_view` (vertical height smoothing lagged
    // during jumping and climbing stairs; see docs/CAMERA-AND-INTERACTION-SPEC.md
    // to re-enable `viewer::camera_view_smoothed`).
    let (eye, look, head) = camera_view(&g.rig, feet, &walk.collision);
    let first_person = head && !filming;
    // In first person the world's camera no longer draws the player's head, but
    // the character sheet's preview and the portrait still do.
    let shown = if first_person {
        own_eyes.shown(&g.rig, own_pose.as_ref())
    } else {
        OwnBody::Whole
    };
    own_body::show(shown);
    // Where the picture has a unit that is not the player.
    let seen = |u: &sim::Unit| {
        let walks = walk.seen_foe(u.id);
        walks.unwrap_or_else(|| to_bevy(u.position))
    };
    for (entity, body, tint, mut t, mut vis, animated, skinned, area_npc) in &mut bodies {
        let Some(u) = g.world.unit(body.0) else {
            continue;
        };
        // A scene places and hides its own cast until it ends.
        if u.id != PLAYER && cutscene.active && cutscene.saved_npcs.contains_key(&entity) {
            continue;
        }
        // A capsule is centred on the body; a skeleton root stands at the
        // feet, where its joint blocks already carry the height. During a
        // cutscene the player stands on the stage's PC mark; otherwise the
        // area's collision places the feet.
        let lift = if animated.is_some() || skinned.is_some() || area_npc.is_some() {
            0.0
        } else {
            0.9
        };
        let at = if u.id == PLAYER {
            if let Some(screen) = creating.as_deref() {
                screen.stand
            } else {
                cutscene
                    .player_pose
                    .map_or(feet, |pose| Vec3::from(pose.position))
            }
        } else {
            seen(u)
        };
        t.translation = at + Vec3::Y * lift;
        if u.id == PLAYER {
            if !filming {
                t.translation += own_shift;
            }
            if let Some(pose) = cutscene.player_pose {
                t.rotation = Quat::from_rotation_y(pose.model_yaw());
            } else {
                // The character models face +Z in their rest pose, while the
                // sim's facing and the camera measure forward as -Z.
                t.rotation = Quat::from_rotation_y(-g.body_yaw + std::f32::consts::PI);
            }
        } else if let Some(goal) = u.target.and_then(|t| g.world.unit(t))
            && u.alive()
        {
            let goal_at = if goal.id == PLAYER { feet } else { seen(goal) };
            // A dressed body faces +Z at rest, as the player's does.
            let turn = if skinned.is_some() {
                std::f32::consts::PI
            } else {
                0.0
            };
            t.rotation = Quat::from_rotation_y(
                -targeting::face_yaw(viewer::from_bevy(at), viewer::from_bevy(goal_at)) + turn,
            );
        } else if u.alive()
            && let Some(yaw) = walk.foes.get(&u.id).and_then(|fw| fw.facing_yaw)
        {
            let turn = if skinned.is_some() {
                std::f32::consts::PI
            } else {
                0.0
            };
            t.rotation = Quat::from_rotation_y(-yaw + turn);
        }
        let colour = match state(&g.world, u) {
            State::Staggered => Color::srgb(0.55, 0.55, 0.6),
            State::WindingUp => Color::srgb(1.0, 0.55, 0.1),
            State::ForceCast => Color::srgb(0.65, 0.3, 0.95),
            State::Blocking => Color::srgb(0.7, 0.85, 1.0),
            State::Normal => tint.1,
        };
        if materials
            .get(&tint.0)
            .is_some_and(|m| m.base_color != colour)
            && let Some(mut m) = materials.get_mut(&tint.0)
        {
            m.base_color = colour;
        }
        // In first person the player's own body is in the camera's way. A
        // dressed body stays on show while dead, until its foe comes back;
        // the shapes vanish as before.
        let shown = u.alive() || skinned.is_some();
        // SWTOR's creator shows no one on its Allegiance page.
        let off_stage = u.id == PLAYER
            && creating
                .as_deref()
                .is_some_and(|s| s.hidden && s.shot.is_some());
        let wanted_vis = if shown && !off_stage {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if *vis != wanted_vis {
            *vis = wanted_vis;
        }
    }
    // A scene hides and moves its cast on purpose.
    if g.talk.is_none() && !cutscene.active && creating.is_none() {
        unseen.run(g, time.elapsed_secs(), |id| {
            let mut all = bodies.iter();
            all.find(|body| body.1.0 == id).map(|body| body.0)
        });
    }
    let mut fov = 0.0;
    if let Some(screen) = creating.as_deref() {
        if let Ok(mut c) = camera.single_mut() {
            *c = match screen.shot {
                Some((shot, _)) => shot,
                None => screen.fallback_camera,
            };
        }
        fov = screen.shot.map_or(0.0, |(_, f)| f);
    } else if let Some(shot) = director_shot {
        let turn = viewer::model::bevy_turn(shot.rotation);
        if let Ok(mut c) = camera.single_mut() {
            *c = Transform::from_translation(Vec3::from(shot.eye)).with_rotation(turn);
        }
        fov = shot.fov_degrees;
    } else if let Some(pose) = legacy_shot {
        let (eye, turn, shot_fov) = talk_camera(&pose);
        if let Ok(mut c) = camera.single_mut() {
            *c = Transform::from_translation(eye).with_rotation(turn);
        }
        fov = shot_fov;
    } else if let Ok(mut c) = camera.single_mut() {
        let mut cam_tf = Transform::from_translation(eye).looking_at(look, Vec3::Y);
        if g.action_camera_shake > 0.005 {
            let kick_rad = (g.action_camera_shake * g.action_camera_shake_phase.sin()).to_radians();
            cam_tf.rotation *= Quat::from_euler(EulerRot::YXZ, 0.0, kick_rad, kick_rad * 0.45);
        }
        *c = cam_tf;
        fov = lens;
        if fov <= 1.0 && action_camera(g) {
            let action_tuned = viewer::tune::ActionMode::current();
            g.action_fov_kick.ease_secs = action_tuned.fov_ease_seconds;
            let target_kick = if !g.menu.gameplay.action_dynamic_fov {
                0.0
            } else if g.world.unit(PLAYER).is_some_and(|u| u.dodge.is_some()) {
                action_tuned.dodge_fov_offset
            } else if g.world.unit(PLAYER).is_some_and(|u| u.action_sprinting) {
                action_tuned.sprint_fov_offset
            } else {
                0.0
            };
            g.action_fov_kick.update(target_kick, dt);
            // The aim zoom has no switch: it is what aiming does.
            fov = (g.action_fov_kick.current_fov(action_tuned.base_fov_degrees)
                + g.aim_zoom.fov_offset(&g.weapon_feel.values()))
            .clamp(1.0, play::camera::FOV_Y_MAX);
        }
        let share = g.rig.head_share();
        if share > 0.0 {
            let aspect = projection
                .single()
                .map_or(play::camera::ASPECT, |p| match p {
                    Projection::Perspective(p) => p.aspect_ratio,
                    _ => play::camera::ASPECT,
                });
            fov = first_person_fov(g, fov, aspect, share);
        }
    }
    if let Ok(mut p) = projection.single_mut() {
        set_fov(&mut p, fov);
        let own_arms = shown == OwnBody::NoHead;
        set_near(&mut p, if own_arms { NEAR_AT_EYES } else { NEAR });
    }
    let target = g
        .world
        .unit(PLAYER)
        .and_then(|u| u.target)
        .and_then(|t| g.world.unit(t))
        .filter(|t| t.alive());
    if let Ok((mut t, mut vis)) = marker.single_mut() {
        match target {
            Some(u) => {
                t.translation = seen(u) + Vec3::Y * 0.03;
                if *vis != Visibility::Visible {
                    *vis = Visibility::Visible;
                }
            }
            None => {
                if *vis != Visibility::Hidden {
                    *vis = Visibility::Hidden;
                }
            }
        }
    }
    let placeable_vis = if g.talk.is_some() {
        Visibility::Hidden
    } else {
        Visibility::Inherited
    };
    for mut vis in &mut placeable_markers {
        if *vis != placeable_vis {
            *vis = placeable_vis;
        }
    }
    for (dv, mut vis) in &mut door_visuals {
        let Some(item) = g.interactables.iter().find(|i| i.id == dv.interactable_id) else {
            continue;
        };
        let want = if dv.show_when_closed == item.closed {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if *vis != want {
            *vis = want;
        }
    }
}

/// The vertical field of view, in degrees, when the camera has gone `share` of
/// the way into the character's head. `fov` is the one from behind the
/// character, or 0 for the viewer's own. What a dodge, a sprint or aiming adds
/// to it stays.
fn first_person_fov(g: &Game, fov: f32, aspect: f32, share: f32) -> f32 {
    use play::camera::{FOV_Y, FOV_Y_MAX, vertical_fov};
    let behind = if action_camera(g) {
        viewer::tune::ActionMode::current().base_fov_degrees
    } else {
        FOV_Y
    };
    let fov = if fov > 1.0 { fov } else { FOV_Y };
    let chosen = vertical_fov(g.menu.gameplay.first_person_fov, aspect);
    (fov + (chosen - behind) * share).clamp(1.0, FOV_Y_MAX)
}

/// A conversation shot's vertical field of view, in degrees (0 when the
/// mark stored none, which keeps the viewer's own).
pub fn set_fov(projection: &mut Projection, degrees: f32) {
    let want = if degrees > 1.0 {
        degrees.to_radians()
    } else {
        FOV_Y.to_radians()
    };
    if let Projection::Perspective(p) = projection
        && (p.fov - want).abs() > 1e-4
    {
        p.fov = want;
    }
}

/// How close to the camera things are still drawn, in metres. In the first person
/// view the character's own arms and weapon can be very close.
const NEAR: f32 = 0.1;
const NEAR_AT_EYES: f32 = 0.04;

fn set_near(projection: &mut Projection, metres: f32) {
    if let Projection::Perspective(p) = projection
        && p.near != metres
    {
        p.near = metres;
    }
}

/// A key a test script pressed (`press:h`), taken once, as the HUD's own
/// window keys take theirs.
/// The movement keys a test script holds (`steer:forward,turn,strafe`), in the
/// classic camera; `None` once it lets go (`steer:0,0,0`).
pub static SCRIPT_STEER: std::sync::Mutex<Option<play::steer::Keys>> = std::sync::Mutex::new(None);
/// Where a test script puts the player (`tp:x,y,z`), in the sim's units.
pub static SCRIPT_TP: std::sync::Mutex<Option<[i32; 3]>> = std::sync::Mutex::new(None);

fn scripted_press(key: KeyCode) -> bool {
    (openhero_state::hooks().scripted_press)(key)
}

#[cfg(test)]
mod respawn_tests {
    use super::*;

    const FOE: EntityId = EntityId(7);

    /// Uses the nearest object, as Interact does with nobody to talk to.
    fn use_near(g: &mut Game, walk: &mut Walk) {
        let n = near_object(g, None).expect("an object in reach").index;
        use_object(g, n, walk, None, None, None, None);
    }

    fn downed_foe() -> World {
        let mut w = World::default();
        let mut foe = sim::Unit::new(FOE, 60_000, [500, 0, 0], true);
        foe.hp = 0;
        w.units.push(foe);
        w
    }

    #[test]
    fn a_world_mob_foe_stays_down_until_its_respawn() {
        let mut w = downed_foe();
        let died = 1_000;
        let delay = respawn_delay_ms(true, true, None).unwrap();
        let mut respawn = vec![(FOE, died + delay)];
        let mut died_at = std::collections::HashMap::from([(FOE, died)]);
        // Ten seconds on, and a minute on, the corpse is still a corpse.
        for later in [10_000, 60_000] {
            revive_due(&mut w, &[], &mut respawn, &mut died_at, died + later);
            assert!(!w.unit(FOE).unwrap().alive(), "back after {later} ms");
            assert_eq!(respawn.len(), 1);
        }
        revive_due(
            &mut w,
            &[],
            &mut respawn,
            &mut died_at,
            died + WORLD_MOB_RESPAWN_MS,
        );
        assert!(w.unit(FOE).unwrap().alive());
        assert!(respawn.is_empty() && died_at.is_empty());
    }

    #[test]
    fn an_authored_time_replaces_the_six_minutes() {
        let mut w = downed_foe();
        let died = 1_000;
        let delay = respawn_delay_ms(true, true, Some(5_000)).unwrap();
        let mut respawn = vec![(FOE, died + delay)];
        let mut died_at = std::collections::HashMap::from([(FOE, died)]);
        revive_due(&mut w, &[], &mut respawn, &mut died_at, died + 4_999);
        assert!(!w.unit(FOE).unwrap().alive());
        revive_due(&mut w, &[], &mut respawn, &mut died_at, died + 5_000);
        assert!(w.unit(FOE).unwrap().alive());
        // The practice arena keeps its own time.
        assert_eq!(
            respawn_delay_ms(false, true, Some(60_000)),
            Some(PRACTICE_RESPAWN_MS)
        );
    }

    #[test]
    fn a_foe_out_of_the_world_comes_back_once_it_is_in_it_again() {
        let mut w = downed_foe();
        let phased = std::mem::take(&mut w.units);
        let mut respawn = vec![(FOE, 5_000)];
        let mut died_at = std::collections::HashMap::from([(FOE, 0)]);
        // Its time comes while a mission keeps it out of the world.
        assert!(revive_due(&mut w, &phased, &mut respawn, &mut died_at, 6_000).is_empty());
        assert_eq!(respawn, [(FOE, 5_000)]);
        w.units = phased;
        // The spawn ledger drops its refilling mark for each one named here.
        let revived = revive_due(&mut w, &[], &mut respawn, &mut died_at, 7_000);
        assert_eq!(revived, [FOE]);
        assert!(w.unit(FOE).unwrap().alive());
        assert!(respawn.is_empty() && died_at.is_empty());
    }

    /// A foe with its post at 5 m, and its body where it stands.
    fn posted(at: [i32; 3]) -> (World, Walk) {
        let home = [500, 0, 0];
        let mut w = World::default();
        let mut foe = sim::Unit::new(FOE, 60_000, at, true);
        foe.brain = Some(sim::ai::Brain::swtor(home, vec![], 300, 1_000, None));
        w.units.push(foe);
        let mut walk = Walk::default();
        let mut fw = FoeWalk::default();
        fw.motion.feet = bevy_to_area(to_bevy(at));
        fw.motion.grounded = true;
        fw.motion.last_ground = Some(fw.motion.feet);
        walk.foes.insert(FOE, fw);
        (w, walk)
    }

    /// How far the foe's body is from its unit, in metres.
    fn apart(w: &World, walk: &Walk) -> f32 {
        area_to_bevy(walk.foes[&FOE].motion.feet).distance(to_bevy(w.unit(FOE).unwrap().position))
    }

    /// One tick in which the foe walks `x` centimetres.
    fn tick(w: &mut World, walk: &mut Walk, x: i32) -> usize {
        let strays = gather_foe_bodies(w, &mut walk.foes).len();
        let before = vec![(FOE, w.unit(FOE).unwrap().position)];
        w.units[0].position[0] += x;
        step_foe_bodies(w, walk, before, 0.025);
        strays
    }

    #[test]
    fn the_body_of_a_foe_that_came_back_goes_with_it() {
        // It fell 30 m from its post, and also right beside it.
        for fell_at in [3_500, 620] {
            let (mut w, mut walk) = posted([fell_at, 0, 0]);
            w.units[0].hp = 0;
            let mut respawn = vec![(FOE, 5_000)];
            revive_due(&mut w, &[], &mut respawn, &mut Default::default(), 5_000);
            assert_eq!(w.unit(FOE).unwrap().position, [500, 0, 0]);
            assert_eq!(tick(&mut w, &mut walk, 0), 1);
            assert!(apart(&w, &walk) < 0.02);
            // Its first steps used to pull the unit back to where it fell.
            assert_eq!(tick(&mut w, &mut walk, 10), 0);
            assert_eq!(w.unit(FOE).unwrap().position, [510, 0, 0]);
            assert!(apart(&w, &walk) < 0.02);
        }
    }

    /// A floor of 20 m by 20 m around the origin, at height 0.
    fn floor() -> std::sync::Arc<viewer::collision::Collision> {
        let corner = |x: f32, z: f32| fmt_swtor::math::V3::new(x, 0.0, z);
        let (a, b) = (corner(-10.0, -10.0), corner(10.0, -10.0));
        let (c, d) = (corner(10.0, 10.0), corner(-10.0, 10.0));
        std::sync::Arc::new(viewer::collision::Collision::from_triangles([
            viewer::collision::Triangle::new(a, d, c),
            viewer::collision::Triangle::new(a, c, b),
        ]))
    }

    /// Ticks until the foe was put back, with the number of times.
    fn fall(w: &mut World, walk: &mut Walk, ticks: usize) -> usize {
        (0..ticks)
            .map(|_| {
                let before = vec![(FOE, w.unit(FOE).unwrap().position)];
                step_foe_bodies(w, walk, before, 0.025).len()
            })
            .sum()
    }

    #[test]
    fn a_foe_with_no_floor_at_its_post_stays_at_its_post() {
        let (mut w, mut walk) = posted([5_000, 0, 300]);
        walk.collision = floor();
        w.units[0].brain.as_mut().unwrap().home = [5_000, 0, 300];
        walk.foes.get_mut(&FOE).unwrap().motion = viewer::collision::Motion {
            feet: bevy_to_area(to_bevy([5_000, 0, 300])),
            ..Default::default()
        };
        // It is put back once, and does not fall again.
        assert_eq!(fall(&mut w, &mut walk, 800), 1);
        assert_eq!(w.unit(FOE).unwrap().position, [5_000, 0, 300]);
        assert!(apart(&w, &walk) < 0.02);
    }

    #[test]
    fn a_foe_that_left_the_floor_goes_back_to_where_it_stood() {
        let (mut w, mut walk) = posted([5_000, 0, 0]);
        walk.collision = floor();
        let motion = &mut walk.foes.get_mut(&FOE).unwrap().motion;
        motion.grounded = false;
        motion.last_ground = Some(bevy_to_area(to_bevy([500, 0, 0])));
        assert_eq!(fall(&mut w, &mut walk, 800), 1);
        let at = w.unit(FOE).unwrap().position;
        assert_eq!([at[0], at[1]], [500, 0]);
        assert!(at[2].abs() <= 5, "it stands on the floor, not at {at:?}");
        assert!(walk.foes[&FOE].motion.grounded);
    }

    #[test]
    fn a_foe_that_falls_onto_a_floor_is_left_alone() {
        let (mut w, mut walk) = posted([500, 0, 4_000]);
        walk.collision = floor();
        walk.foes.get_mut(&FOE).unwrap().motion.grounded = false;
        assert_eq!(fall(&mut w, &mut walk, 800), 0);
        assert!(w.unit(FOE).unwrap().position[2].abs() <= 5);
    }

    #[test]
    fn a_foe_in_the_world_always_walks() {
        let (mut w, mut walk) = posted([500, 0, 0]);
        walk.foes.get_mut(&FOE).unwrap().active = false;
        assert_eq!(tick(&mut w, &mut walk, 10), 1);
        assert!(walk.foes[&FOE].active && walk.foes[&FOE].moving);
        assert!(apart(&w, &walk) < 0.02);
    }

    #[test]
    fn a_small_difference_is_no_reason_to_move_a_body() {
        let (w, mut walk) = posted([500, 0, 0]);
        walk.foes.get_mut(&FOE).unwrap().motion.feet.y += 0.3;
        let before = walk.foes[&FOE].motion.feet;
        assert!(gather_foe_bodies(&w, &mut walk.foes).is_empty());
        assert_eq!(walk.foes[&FOE].motion.feet, before);
    }

    #[test]
    fn a_foe_that_keeps_its_height_does_not_fall_after_it_was_put_back() {
        let (w, mut walk) = posted([500, 0, 300]);
        let fw = walk.foes.get_mut(&FOE).unwrap();
        fw.facing_yaw = Some(1.0);
        place_foe_body(fw, &w.units[0]);
        assert!(!fw.motion.grounded && fw.facing_yaw.is_none());
        fw.motion.grounded = true;
        place_foe_body(fw, &w.units[0]);
        assert!(fw.motion.grounded);
    }

    #[test]
    fn a_dynamic_event_foe_never_comes_back() {
        assert_eq!(respawn_delay_ms(true, false, Some(5_000)), None);
    }

    #[test]
    fn a_body_stays_whole_until_its_foe_is_about_to_come_back() {
        let back = 1_000 + WORLD_MOB_RESPAWN_MS;
        assert_eq!(corpse_fade(Some(back), 1_000), 0.0);
        assert_eq!(corpse_fade(Some(back), back - CORPSE_FADE_MS), 0.0);
        assert!((corpse_fade(Some(back), back - CORPSE_FADE_MS / 2) - 0.5).abs() < 1e-6);
        assert_eq!(corpse_fade(Some(back), back), 1.0);
        // A mission's foe never comes back, and its body stays.
        assert_eq!(corpse_fade(None, u64::MAX), 0.0);
    }

    #[test]
    fn a_fighter_takes_its_post_out_of_the_talkers() {
        let mut g = crate::new_game(false);
        let me = g.world.unit(PLAYER).expect("player").position;
        let at = |x: i32| [me[0] + x, me[1], me[2]];
        let npc = |record: &str, x: i32| Npc {
            name: record.into(),
            record: record.into(),
            position: at(x),
            conversation: Some("cnv.a".into()),
            screen_name: None,
            phased_out: false,
            vendor_packages: vec![],
            vendor_repair: false,
            encounter: None,
            stands: None,
        };
        g.npcs = vec![
            npc("spn.thug", 100),
            npc("spn.thug", 5_000),
            npc("spn.guard", 200),
        ];
        let mut post = |id: u32, record: &str, x: i32, hostile: bool| {
            let mut u = sim::Unit::new(EntityId(id), 100, at(x), hostile);
            u.brain = Some(sim::ai::Brain::swtor(at(x), vec![], 300, 1_000, None));
            // It has walked away from its post.
            u.position = at(x + 1_500);
            g.world.units.push(u);
            g.foe_spawners.insert(EntityId(id), (record.into(), None));
        };
        post(900, "spn.thug", 100, true);
        post(901, "spn.guard", 200, false);
        let talks = |g: &Game| -> Vec<bool> {
            let posts = fought_posts(g);
            g.npcs.iter().map(|n| !is_fought(&posts, n)).collect()
        };
        // The enemy's own post is taken; its namesake's elsewhere and the
        // friendly guard's are not.
        assert_eq!(talks(&g), [false, true, true]);
        assert_eq!(near_npc(&g).map(|n| n.record.as_str()), Some("spn.guard"));
        // Nothing changes when the enemy dies, and a dead guard stops talking.
        for u in g.world.units.iter_mut().filter(|u| u.id != PLAYER) {
            u.hp = 0;
        }
        assert_eq!(talks(&g), [false, true, false]);
        assert!(near_npc(&g).is_none());
    }

    /// A script sent the commander 12 m from his spawner, and the player can
    /// talk to him there and nowhere else.
    #[test]
    fn a_character_who_walked_away_talks_where_he_is() {
        let mut g = crate::new_game(false);
        let me = g.world.unit(PLAYER).expect("player").position;
        g.npcs = vec![Npc {
            name: "spn.commander".into(),
            record: "spn.commander".into(),
            position: [me[0] + 1_200, me[1], me[2]],
            conversation: Some("cnv.a".into()),
            screen_name: None,
            phased_out: false,
            vendor_packages: vec![],
            vendor_repair: false,
            encounter: None,
            stands: None,
        }];
        assert!(near_npc(&g).is_none());
        g.npcs[0].stands = Some([me[0] + 150, me[1], me[2]]);
        assert!(near_npc(&g).is_some());
        // And the other way round: his post is near, and he is not.
        g.npcs[0].position = [me[0] + 100, me[1], me[2]];
        g.npcs[0].stands = Some([me[0] + 1_200, me[1], me[2]]);
        assert!(near_npc(&g).is_none());
    }

    #[test]
    fn a_practice_foe_comes_back_soon() {
        let mut w = downed_foe();
        let mut respawn = vec![(FOE, respawn_delay_ms(false, false, None).unwrap())];
        revive_due(
            &mut w,
            &[],
            &mut respawn,
            &mut Default::default(),
            PRACTICE_RESPAWN_MS,
        );
        let foe = w.unit(FOE).unwrap();
        assert!(foe.alive());
        assert_eq!(foe.hp, foe.max_hp);
    }

    #[test]
    fn encounter_cleared_requires_zero_members_across_world_phased_and_pending() {
        let mut g = crate::new_game(false);
        let dead = EntityId(10);
        let mate_live = EntityId(11);
        let mate_phased = EntityId(12);
        let enc_fqn = "enc.esseles.boss_squad";

        let make_unit = |id: EntityId, hp: i64, group: Option<u32>| {
            let mut u = sim::Unit::new(id, 1_000, [0, 0, 0], true);
            u.hp = hp;
            u.brain = Some(sim::ai::Brain::swtor([0, 0, 0], vec![], 200, 1000, group));
            u
        };

        g.world.units.push(make_unit(dead, 0, Some(7)));
        g.world.units.push(make_unit(mate_live, 500, Some(7)));
        g.foe_spawners
            .insert(dead, (enc_fqn.into(), Some(enc_fqn.into())));
        g.foe_spawners
            .insert(mate_live, (enc_fqn.into(), Some(enc_fqn.into())));

        // Still a living member in g.world.units.
        assert!(encounter_has_remaining_members(
            &g,
            &[],
            None,
            dead,
            Some(enc_fqn),
            Some(7)
        ));

        // Kill mate_live, move mate_phased into g.phased_units.
        g.world.units.retain(|u| u.id != mate_live);
        g.phased_units.push(make_unit(mate_phased, 500, Some(7)));
        assert!(encounter_has_remaining_members(
            &g,
            &[],
            None,
            dead,
            Some(enc_fqn),
            Some(7)
        ));

        // Remove mate_phased, add unspawned member in PendingAreaNpcs.
        g.phased_units.clear();
        let pending_spawner = viewer::model::Spawner {
            name: "slot_b".into(),
            path: "slot_b".into(),
            fqn: enc_fqn.into(),
            kind: viewer::model::SpawnerKind::Creature,
            encounter: Some(swtor_world::spawners::EncounterSlot {
                fqn: enc_fqn.into(),
                slot: "B".into(),
            }),
            encounter_instance: Some(900),
            idle: None,
            position: [80.0, 0.0, 0.0],
            rotation: fmt_swtor::math::Quat::IDENTITY,
        };
        assert!(encounter_has_remaining_members(
            &g,
            std::slice::from_ref(&pending_spawner),
            None,
            dead,
            Some(enc_fqn),
            Some(7)
        ));

        // A different encounter instance (group 8 -> inst 901) does not block group 7 (inst 900).
        let mut pe = crate::armory::PendingAreaEnemies::default();
        pe.encounter_groups.insert(800, 7);
        let other_instance = viewer::model::Spawner {
            encounter_instance: Some(901),
            idle: None,
            ..pending_spawner.clone()
        };
        assert!(!encounter_has_remaining_members(
            &g,
            &[other_instance],
            Some(&pe),
            dead,
            Some(enc_fqn),
            Some(7)
        ));

        // Once pending is empty too, zero active members remain.
        assert!(!encounter_has_remaining_members(
            &g,
            &[],
            Some(&pe),
            dead,
            Some(enc_fqn),
            Some(7)
        ));
    }

    #[test]
    fn report_mission_changes_collects_quest_lifecycle_hydra_hooks() {
        use swtor_story::quests::{Change, Mission, MissionStep, MissionTask, Missions};
        let hook = |s: &str, h: &str| Some((s.to_string(), h.to_string()));
        let key1 = fmt_swtor::qst::task_key(1, 2, 1);
        let m = Mission {
            id: 0xe000_0055,
            name: "qst.esseles".into(),
            steps: vec![
                MissionStep {
                    branch: 1,
                    number: 2,
                    hydra_on_success: hook("hyd.q", "step2_success"),
                    tasks: vec![MissionTask {
                        number: 1,
                        key: key1,
                        count: 2,
                        hydra_on_increment: hook("hyd.q", "t1_inc"),
                        hydra_on_success: hook("hyd.q", "t1_done"),
                        ..Default::default()
                    }],
                    ..Default::default()
                },
                MissionStep {
                    branch: 1,
                    number: 3,
                    hydra_on_start: hook("hyd.q", "step3_start"),
                    hydra_on_success: hook("hyd.q", "step3_success"),
                    tasks: vec![MissionTask {
                        number: 1,
                        key: fmt_swtor::qst::task_key(1, 3, 1),
                        count: 1,
                        hydra_on_start: hook("hyd.q", "t3_start"),
                        ..Default::default()
                    }],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let missions = Missions::from_list(vec![m]);
        let changes = vec![
            Change::Tick {
                mission: 0,
                step: 2,
                key: key1,
                count: 1,
                needed: 2,
            },
            Change::Tick {
                mission: 0,
                step: 2,
                key: key1,
                count: 2,
                needed: 2,
            },
            Change::Advanced {
                mission: 0,
                from: 2,
                to: 3,
            },
            Change::Completed { mission: 0 },
        ];
        assert_eq!(
            collect_change_hydra_hooks(&missions, &changes),
            vec![
                ("hyd.q".into(), "t1_inc".into()),
                ("hyd.q".into(), "t1_inc".into()),
                ("hyd.q".into(), "t1_done".into()),
                ("hyd.q".into(), "step2_success".into()),
                ("hyd.q".into(), "step3_start".into()),
                ("hyd.q".into(), "t3_start".into()),
                ("hyd.q".into(), "step3_success".into()),
            ]
        );
    }

    #[test]
    fn kolto_and_ability_execution_cover_heal_hot_and_aura_representations() {
        let mut world = World::default();
        let mut player = sim::Unit::new(PLAYER, 10_000, [0, 0, 0], false);
        player.hp = 2_000;
        world.units.push(player);

        // 1) Direct def.heal representation.
        let direct_id = play::AbilityId(9101);
        let mut direct_def = sim::AbilityDef::healing(
            direct_id,
            sim::Heal {
                coefficient: 1.0,
                standard_health: 20.0,
                share: (1.0, 1.0),
            },
            0,
        );
        direct_def.cost = 5_000;
        assert!(apply_ability_on_world(
            &mut world,
            PLAYER,
            PLAYER,
            &direct_def
        ));
        assert_eq!(world.unit(PLAYER).unwrap().hp, 4_000);
        assert!(world.events.iter().any(|e| matches!(
            e,
            Event::Healed {
                on,
                ability,
                amount: 2_000,
                ..
            } if *on == PLAYER && *ability == direct_id
        )));

        // 2) Periodic HoT representation (def.periodic).
        let hot_id = play::AbilityId(9102);
        let mut hot_def = sim::AbilityDef::instant(hot_id, 0, 0);
        hot_def.periodic = Some(sim::PeriodicEffect {
            tick_amount: 500,
            interval_ms: 1_000,
            duration_ms: 3_000,
            is_heal: true,
        });
        assert!(apply_ability_on_world(&mut world, PLAYER, PLAYER, &hot_def));
        assert_eq!(world.periodics.len(), 1);
        for _ in 0..40 {
            world.step(&[]);
        }
        assert_eq!(world.unit(PLAYER).unwrap().hp, 4_500);

        // 3) Aura heal_on_apply representation (def.auras).
        let aura_id = play::AbilityId(9103);
        let mut aura = sim::aura::AuraDef::new(aura_id, 5_000);
        aura.heal_on_apply = 200; // 20% of max_hp = 2_000
        let mut aura_def = sim::AbilityDef::instant(aura_id, 0, 0);
        aura_def.auras.push(sim::aura::AuraUse {
            aura,
            on_self: false,
            whom: None,
        });
        assert!(apply_ability_on_world(
            &mut world, PLAYER, PLAYER, &aura_def
        ));
        assert_eq!(world.unit(PLAYER).unwrap().hp, 6_500);
        assert!(world.events.iter().any(|e| matches!(
            e,
            Event::Healed {
                on,
                ability,
                amount: 2_000,
                ..
            } if *on == PLAYER && *ability == aura_id
        )));
    }

    #[test]
    fn kolto_stations_resist_damage_break_and_consume_once_while_terminals_stay_reusable() {
        let kolto = play::interact::Interactable {
            id: 1,
            name: "kolto tank".into(),
            record: "plc.location.flashpoint.republic.act_one.capital.kolto_station".into(),
            kind: play::interact::InteractableKind::Terminal,
            position: [0.0, 0.0, 0.0],
            bounds: None,
            reach_m: 4.0,
            channel_ms: 1_500,
            restricted: false,
            phased_out: false,
            closed: false,
            collider_index: None,
            destroys: false,
            use_ability: Some((42, "abl.world_design.utility.kolto_heal".into())),
        };
        let terminal = play::interact::Interactable {
            id: 2,
            name: "bridge console".into(),
            record: "plc.location.flashpoint.republic.act_one.capital.navigation_terminal".into(),
            kind: play::interact::InteractableKind::Terminal,
            position: [1.0, 0.0, 0.0],
            bounds: None,
            reach_m: 4.0,
            channel_ms: 1_500,
            restricted: false,
            phased_out: false,
            closed: false,
            collider_index: None,
            destroys: false,
            use_ability: None,
        };
        assert!(is_kolto_interactable(&kolto));
        assert!(!is_kolto_interactable(&terminal));

        let hit_events = vec![Event::Hit {
            by: EntityId(99),
            on: PLAYER,
            ability: play::AbilityId(1),
            amount: 500,
            critical: false,
            shielded: false,
            absorbed: 0,
            periodic: false,
        }];
        let list = [kolto.clone(), terminal.clone()];
        assert!(!channel_broken_by_damage(&list, kolto.id, &hit_events));
        assert!(channel_broken_by_damage(&list, terminal.id, &hit_events));

        let mut g = crate::new_game(false);
        if let Some(me) = g.world.units.iter_mut().find(|u| u.id == PLAYER) {
            me.max_hp = 10_000;
            me.hp = 2_500;
        }
        g.interactables = list.to_vec();
        let mut cache = ResolvedAbilityCache::default();
        let use_ability = g.interactables[0].use_ability.clone();
        let kolto = is_kolto_interactable(&g.interactables[0]);
        execute_placeable_use_ability(&mut g, &mut cache, None, None, None, use_ability, kolto);
        assert!(g.world.unit(PLAYER).unwrap().hp > 2_500);
        assert!(g.world.events.iter().any(|e| matches!(
            e,
            Event::Healed { on, amount, .. } if *on == PLAYER && *amount > 0
        )));
    }

    #[test]
    fn door_state_sync_toggles_collision_and_prevents_softlocks_without_unlock_script() {
        let _guard = viewer_area::hydra_runner::test_guard();
        viewer_area::hydra_runner::clear_area_state();

        let mut g = crate::new_game(false);
        let mut walk = Walk::default();
        g.interactables = vec![
            play::interact::Interactable {
                id: 1_000_010,
                name: "Airlock Door".into(),
                record: "plc.generic.door.repship_airlock".into(),
                kind: play::interact::InteractableKind::Door,
                position: [1.0, 0.0, 0.0],
                bounds: None,
                reach_m: play::interact::DEFAULT_INTERACT_REACH_M,
                channel_ms: 0,
                restricted: false,
                phased_out: false,
                closed: true,
                collider_index: None,
                destroys: false,
                use_ability: None,
            },
            play::interact::Interactable {
                id: 1_000_011,
                name: "Locked Side Door".into(),
                record: "plc.generic.door.repship_smalldoor_basic".into(),
                kind: play::interact::InteractableKind::Door,
                position: [10.0, 0.0, 0.0],
                bounds: None,
                reach_m: play::interact::DEFAULT_INTERACT_REACH_M,
                channel_ms: 0,
                restricted: false,
                phased_out: false,
                closed: true,
                collider_index: None,
                destroys: false,
                use_ability: None,
            },
        ];

        // Keyboard interact opens unlocked door without softlocking.
        use_near(&mut g, &mut walk);
        assert!(!g.interactables[0].closed);
        assert_eq!(g.used_object, Some(1_000_010));
        g.used_object = None;

        // Hydra transitions: FusionCut opens Airlock; Locked on a door WITHOUT an unlock script
        // keeps restricted = false so the player cannot be softlocked.
        let unlock_scripts =
            viewer_area::area_stream::AreaDoorUnlockScripts(std::collections::HashSet::from([
                "plc.generic.door.repship_airlock".into(),
            ]));
        g.interactables[0].closed = true;
        for open_state in [
            "Open",
            "Disturbed",
            "Destroyed",
            "Inactive",
            "Hidden",
            "FusionCut",
        ] {
            g.interactables[0].closed = true;
            apply_state_string_to_interactable(&mut g.interactables[0], open_state, true);
            assert!(!g.interactables[0].closed, "{open_state} must open door");
            assert!(!g.interactables[0].restricted);
        }
        for closed_state in ["Closed", "Active", "On"] {
            apply_state_string_to_interactable(&mut g.interactables[0], closed_state, true);
            assert!(g.interactables[0].closed, "{closed_state} must close door");
            assert!(!g.interactables[0].restricted);
        }
        let mut lounge_door = play::interact::Interactable {
            id: 1_000_012,
            name: "Lounge Door".into(),
            record:
                "plc.location.flashpoint.republic.act_one.capital.object.repship_smalldoor_lounge"
                    .into(),
            kind: play::interact::InteractableKind::Door,
            position: [0.0, 0.0, 0.0],
            bounds: None,
            reach_m: play::interact::DEFAULT_INTERACT_REACH_M,
            channel_ms: 0,
            closed: true,
            restricted: true,
            phased_out: false,
            collider_index: None,
            destroys: false,
            use_ability: None,
        };
        apply_state_string_to_interactable(&mut lounge_door, "Off", true);
        assert!(
            !lounge_door.closed,
            "Off must open repship_smalldoor_lounge"
        );
        assert!(!lounge_door.restricted);

        // Locked WITH an unlock script restricts the door; WITHOUT an unlock script it stays openable.
        let can_unlock_0 = viewer_area::area_stream::door_has_unlock_script(
            &unlock_scripts.0,
            &g.interactables[0].record,
            &g.interactables[0].name,
        );
        let can_unlock_1 = viewer_area::area_stream::door_has_unlock_script(
            &unlock_scripts.0,
            &g.interactables[1].record,
            &g.interactables[1].name,
        );
        apply_state_string_to_interactable(&mut g.interactables[0], "Locked", can_unlock_0);
        assert!(g.interactables[0].closed && g.interactables[0].restricted);

        apply_state_string_to_interactable(&mut g.interactables[1], "Locked", can_unlock_1);
        assert!(g.interactables[1].closed);
        assert!(
            !g.interactables[1].restricted,
            "door without unlock script must not softlock"
        );
        g.interactables[0].position = [50.0, 0.0, 0.0];
        g.interactables[1].position = [1.5, 0.0, 0.0];
        use_near(&mut g, &mut walk);
        assert!(
            !g.interactables[1].closed,
            "player must still toggle door open"
        );

        viewer_area::hydra_runner::clear_area_state();
    }

    /// High-Tech Savages on the installed mission: the cache's door opens by
    /// its panel, whose step comes before the cache's.
    #[test]
    fn the_tech_cache_waits_for_its_doors_panel() {
        let Some(install) =
            tor_vfs::Install::find().and_then(|root| tor_vfs::Install::open(&root).ok())
        else {
            return;
        };
        let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
        let missions = swtor_story::quests::Missions::load(&install, &catalog, "en-us");
        let savages = missions
            .find("qst.location.tython.class.jedi_knight.high_tech_savages")
            .expect("high_tech_savages");
        let object = |leaf: &str| {
            let record = format!("plc.location.tython.class.jedi_knight.high_tech_savages.{leaf}");
            play::interact::Interactable {
                id: 1,
                name: leaf.into(),
                kind: viewer_area::area_stream::classify_placeable_kind(
                    &record,
                    swtor_story::placeables::is_door_record(&record),
                    false,
                    false,
                    false,
                    false,
                ),
                record,
                position: [0.0; 3],
                bounds: None,
                reach_m: play::interact::DEFAULT_INTERACT_REACH_M,
                channel_ms: 0,
                restricted: false,
                phased_out: false,
                closed: true,
                collider_index: None,
                destroys: false,
                use_ability: None,
            }
        };
        let (door, panel, cache) = (
            object("cache_door"),
            object("cache_door_panel"),
            object("tech_cache"),
        );
        assert_eq!(door.kind, play::interact::InteractableKind::Door);
        assert_eq!(panel.kind, play::interact::InteractableKind::Terminal);
        let switches =
            viewer_area::area_stream::AreaSwitches([panel.record.clone()].into_iter().collect());
        let locked = |log: &sim::quests::Log| {
            [&door, &panel, &cache]
                .map(|item| mission_lock(&missions, log, item, Some(&switches)).unwrap())
        };
        let mut log = sim::quests::Log::default();
        log.take(savages.id);
        log.set_step(savages.id, 5);
        assert_eq!(locked(&log), [true, true, true]);
        log.set_step(savages.id, 6);
        assert_eq!(locked(&log), [true, false, true]);
        missions.record_interact(&mut log, &panel.record);
        assert_eq!(log.step(savages.id), Some(7));
        // The panel still opens the door for a player who comes back.
        assert_eq!(locked(&log), [true, false, false]);
        // The cache's choice is still open for one who leaves it alone.
        missions.record_greeting(&mut log, &cache.record);
        assert_eq!(log.step(savages.id), Some(2001));
        assert_eq!(locked(&log), [true, false, false]);
        log.set_step(savages.id, 2002);
        assert_eq!(locked(&log), [true, false, true]);
        // T7 speaks in the cache's scene, whose last line then summons him.
        let t7 = "npc.location.tython.class.jedi_knight.multi_new.t7".to_string();
        assert!(missions.record_spoken(&mut log, &[]).is_empty());
        missions.record_spoken(&mut log, &[t7]);
        assert_eq!(log.step(savages.id), Some(6001));
        let changes = missions.record_node_hook(&mut log, savages.id, 0x4091_f2e4_4710_4ede, 1);
        assert_eq!(log.step(savages.id), Some(6002));
        let hooks = collect_change_hydra_hooks(&missions, &changes);
        assert!(
            hooks.iter().any(|h| format!("{h:?}").contains("Summon T7")),
            "{hooks:?}"
        );
        log.finish(savages.id);
        assert_eq!(locked(&log), [false, false, true]);
    }

    #[test]
    fn using_the_near_object_triggers_loot_chest_and_credits_skip_hidden_quests() {
        let mut g = crate::new_game(false);
        let mut walk = Walk::default();
        g.interactables.push(play::interact::Interactable {
            id: 1_000_020,
            name: "Security Chest".into(),
            record: "plc.esseles.security_chest".into(),
            kind: play::interact::InteractableKind::LootChest,
            position: [1.5, 0.0, 0.0],
            bounds: None,
            reach_m: play::interact::DEFAULT_INTERACT_REACH_M,
            channel_ms: 0,
            restricted: false,
            phased_out: false,
            closed: false,
            collider_index: None,
            destroys: false,
            use_ability: None,
        });

        use_near(&mut g, &mut walk);
        assert_eq!(g.used_object, Some(1_000_020));
    }

    #[test]
    fn vendor_npcs_are_detected_by_near_npc_and_queued_for_open() {
        static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = TEST_LOCK.lock().unwrap();
        let _ = take_vendor_open();

        let mut g = crate::new_game(false);
        let pos = g.world.unit(PLAYER).expect("player").position;
        let vendor = Npc {
            name: "vendor_medium_armor".into(),
            record: "spn.tython.vendor_medium_armor".into(),
            position: [pos[0] + 100, pos[1], pos[2]],
            conversation: None,
            screen_name: Some("Armor Vendor".into()),
            phased_out: false,
            vendor_packages: vec!["pkg.vendor.tier01.armor.medium".into()],
            vendor_repair: true,
            encounter: None,
            stands: None,
        };
        let taxi = Npc {
            name: "taxi_droid".into(),
            record: "spn.tython.taxi.droid".into(),
            vendor_packages: vec!["pkg.vendor.unused".into()],
            ..vendor.clone()
        };
        g.npcs.push(vendor.clone());
        g.npcs.push(taxi.clone());

        let found = near_npc(&g).expect("vendor npc in reach");
        assert_eq!(found.record, vendor.record);
        assert!(npc_opens_vendor(&g, &vendor));
        assert!(!npc_opens_vendor(&g, &taxi));

        request_vendor_open(vendor.clone());
        let taken = take_vendor_open().expect("queued vendor");
        assert_eq!(taken.record, vendor.record);
        assert!(take_vendor_open().is_none());
    }

    #[test]
    fn who_plays_a_waiting_intro_is_talked_to_without_a_conversation_of_their_own() {
        // Every other test sees the same hooks as before.
        openhero_state::register_hooks(openhero_state::OpenHeroHooks {
            has_pending_intro: |npc| npc == "plays_the_test_intro",
            ..Default::default()
        });
        let mut g = crate::new_game(false);
        let pos = g.world.unit(PLAYER).expect("player").position;
        let npc = |name: &str| Npc {
            name: name.into(),
            record: format!("spn.test.{name}"),
            position: [pos[0] + 100, pos[1], pos[2]],
            conversation: None,
            screen_name: None,
            phased_out: false,
            vendor_packages: vec![],
            vendor_repair: false,
            encounter: None,
            stands: None,
        };
        g.npcs = vec![npc("says_nothing"), npc("plays_the_test_intro")];
        assert_eq!(near_npc_index(&g), Some(1));
        g.npcs[1].phased_out = true;
        assert_eq!(near_npc_index(&g), None);
    }

    #[test]
    fn strafe_reversal_sweeps_through_front_at_linear_rate() {
        let mut g = crate::new_game(false);
        g.rig.mode = Mode::Classic;
        g.facing = 0.0;
        g.loco_bearing = -std::f32::consts::FRAC_PI_2;
        g.body_yaw = (-std::f32::consts::FRAC_PI_2).rem_euclid(std::f32::consts::TAU);
        // Strafe right (+x) from facing 0 (+y): target bearing is +90 deg.
        g.movement = (1.0, 0.0);
        // At 700 deg/s, 0.13 s moves 91 deg: -90 -> +1 deg (passes through 0, never +-180).
        update_body_yaw(&mut g, 0.13);
        assert!(
            g.loco_bearing > 0.0 && g.loco_bearing < 0.05,
            "loco_bearing={}",
            g.loco_bearing
        );
        // Another 0.15 s reaches +90 deg.
        update_body_yaw(&mut g, 0.15);
        assert!((g.loco_bearing - std::f32::consts::FRAC_PI_2).abs() < 1e-5);
        assert!((g.body_yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-5);
    }

    #[test]
    fn strafe_release_ramps_without_early_snap() {
        let mut g = crate::new_game(false);
        g.rig.mode = Mode::Classic;
        g.facing = 0.0;
        // Start at 20 deg (< 0.5 rad, which previously snapped immediately).
        g.loco_bearing = 20.0_f32.to_radians();
        g.movement = (0.0, 0.0);
        // 0.01 s at 700 deg/s steps 7 deg -> 13 deg (no premature snap).
        update_body_yaw(&mut g, 0.01);
        assert!((g.loco_bearing.to_degrees() - 13.0).abs() < 0.1);
        // Within 1 deg snaps cleanly to 0.
        g.loco_bearing = 0.8_f32.to_radians();
        update_body_yaw(&mut g, 0.001);
        assert_eq!(g.loco_bearing, 0.0);
    }

    #[test]
    fn back_diagonal_targets_opposite_bearing() {
        let mut g = crate::new_game(false);
        g.rig.mode = Mode::Classic;
        g.facing = 0.0;
        // S+E moves (+1, -1): rel is +135 deg (> 95 deg), so backpedal bearing is -45 deg.
        g.movement = (1.0, -1.0);
        update_body_yaw(&mut g, 0.5);
        assert!((g.loco_bearing + std::f32::consts::FRAC_PI_4).abs() < 1e-5);
        // S+Q moves (-1, -1): rel is -135 deg, so backpedal bearing is +45 deg.
        g.loco_bearing = 0.0;
        g.movement = (-1.0, -1.0);
        update_body_yaw(&mut g, 0.5);
        assert!((g.loco_bearing - std::f32::consts::FRAC_PI_4).abs() < 1e-5);
    }

    #[test]
    fn action_mode_clamps_loco_bearing_to_aim_limit() {
        let mut g = crate::new_game(false);
        g.rig.mode = Mode::Action;
        g.facing = 0.0;
        g.movement = (1.0, 0.0);
        update_body_yaw(&mut g, 0.5);
        let limit = viewer::tune::Animation::current()
            .aim_limit_degrees
            .to_radians();
        assert!((g.loco_bearing - limit).abs() < 1e-5);
        // So does the first person view in the other styles.
        g.rig.mode = Mode::Classic;
        update_body_yaw(&mut g, 0.5);
        assert!(g.loco_bearing > limit + 0.1);
        g.rig.into_head = 1.0;
        update_body_yaw(&mut g, 0.5);
        assert!((g.loco_bearing - limit).abs() < 1e-5);
    }

    #[test]
    fn guard_looks_skips_stops_when_previous_empty_and_tags_looks_only() {
        let mut g = crate::new_game(false);
        assert!(g.world.units.len() >= 2);
        let source = g.world.units[0].id;
        let target = g.world.units[1].id;
        let aura_id = play::AbilityId(500);
        let from_id = play::AbilityId(501);
        let look_near = play::AbilityId(502);
        let look_far = play::AbilityId(503);

        let mut def = sim::aura::AuraDef::new(aura_id, 10_000);
        def.from = from_id;
        def.looks = vec![
            sim::aura::AuraLook {
                id: look_near,
                min_cm: Some(0),
                max_cm: Some(1600),
            },
            sim::aura::AuraLook {
                id: look_far,
                min_cm: Some(1600),
                max_cm: Some(7500),
            },
        ];

        g.world.auras.push(sim::aura::Aura {
            def,
            source,
            target,
            stacks: 1,
            started: 0,
            ends: g.world.now + 10_000,
            next_tick: 0,
            absorb_left: 0,
            health_added: 0,
            charges: 0,
            ticks: 0,
            cut: false,
        });

        let mut cues = viewer_bodies::fx::FxCues::default();
        let mut stops = viewer_bodies::fx::FxLookStops::default();
        let mut seen = std::collections::HashMap::new();

        // Out of all look ranges (> 75m): `seen` gets empty list, no cue or stop emitted.
        g.world.units[0].position = [0, 0, 0];
        g.world.units[1].position = [10_000, 0, 0];
        guard_looks(&g, &mut cues, &mut stops, &mut seen);
        assert!(cues.0.is_empty());
        assert!(stops.0.is_empty());

        // Move into near range (10m): previous was empty, so NO stop is emitted; cue is HitPart::Looks.
        g.world.units[1].position = [1000, 0, 0];
        guard_looks(&g, &mut cues, &mut stops, &mut seen);
        assert!(
            stops.0.is_empty(),
            "must not emit look_stops from empty previous"
        );
        assert_eq!(cues.0.len(), 1);
        assert_eq!(cues.0[0].part, viewer_bodies::fx::HitPart::Looks);
        cues.0.clear();

        // Cross 16m boundary (20m): previous was non-empty -> emits 1 stop + 1 HitPart::Looks cue.
        g.world.units[1].position = [2000, 0, 0];
        guard_looks(&g, &mut cues, &mut stops, &mut seen);
        assert_eq!(stops.0, vec![(source, target, from_id)]);
        assert_eq!(cues.0.len(), 1);
        assert_eq!(cues.0[0].part, viewer_bodies::fx::HitPart::Looks);
        stops.0.clear();
        cues.0.clear();

        // Move back out (> 75m) -> emits stop, then aura ends while empty -> no extra stop.
        g.world.units[1].position = [10_000, 0, 0];
        guard_looks(&g, &mut cues, &mut stops, &mut seen);
        assert_eq!(stops.0, vec![(source, target, from_id)]);
        assert!(cues.0.is_empty());
        stops.0.clear();

        g.world.auras.clear();
        guard_looks(&g, &mut cues, &mut stops, &mut seen);
        assert!(stops.0.is_empty());
    }

    #[test]
    fn guard_looks_isolates_stops_per_ward_target() {
        let mut g = crate::new_game(false);
        assert!(g.world.units.len() >= 2);
        let source = g.world.units[0].id;
        let ward_1 = g.world.units[1].id;
        let mut ward_2_unit = g.world.units[1].clone();
        let ward_2 = EntityId(99_002);
        ward_2_unit.id = ward_2;
        g.world.units.push(ward_2_unit);

        let aura_id = play::AbilityId(600);
        let from_id = play::AbilityId(601);
        let look_near = play::AbilityId(602);
        let mut def = sim::aura::AuraDef::new(aura_id, 10_000);
        def.from = from_id;
        def.looks = vec![sim::aura::AuraLook {
            id: look_near,
            min_cm: Some(0),
            max_cm: Some(1600),
        }];

        for target in [ward_1, ward_2] {
            g.world.auras.push(sim::aura::Aura {
                def: def.clone(),
                source,
                target,
                stacks: 1,
                started: 0,
                ends: g.world.now + 10_000,
                next_tick: 0,
                absorb_left: 0,
                health_added: 0,
                charges: 0,
                ticks: 0,
                cut: false,
            });
        }

        let mut cues = viewer_bodies::fx::FxCues::default();
        let mut stops = viewer_bodies::fx::FxLookStops::default();
        let mut seen = std::collections::HashMap::new();

        // Both wards start within 10m -> two Looks cues, no stops.
        g.world.units[0].position = [0, 0, 0];
        g.world.units[1].position = [1000, 0, 0];
        g.world.units[2].position = [1000, 0, 0];
        guard_looks(&g, &mut cues, &mut stops, &mut seen);
        assert_eq!(cues.0.len(), 2);
        assert!(stops.0.is_empty());
        cues.0.clear();

        // Only ward_1 moves out of range (20m) -> stops ONLY (source, ward_1, from_id).
        g.world.units[1].position = [2000, 0, 0];
        guard_looks(&g, &mut cues, &mut stops, &mut seen);
        assert_eq!(stops.0, vec![(source, ward_1, from_id)]);
        assert!(cues.0.is_empty());
    }

    #[test]
    fn what_is_gathered_waits_for_the_worker_that_reads_the_items() {
        let mut runtime = GatheringRuntime::default();
        assert!(runtime.items(None).entries.is_empty());

        let read = Arc::new(ItemCatalog::default());
        let made = read.clone();
        runtime.reading = Some(viewer::loaders::pool().spawn(async move {
            std::thread::sleep(std::time::Duration::from_millis(20));
            Some(made)
        }));
        assert!(Arc::ptr_eq(&runtime.items(None), &read));
        // It is kept for the next time.
        assert!(Arc::ptr_eq(&runtime.items(None), &read));
    }

    #[test]
    fn gathering_harvest_grants_materials_increments_skill_and_respawns() {
        use swtor_story::crafting::{CraftingRules, CraftingState, CrewSkill};
        use swtor_story::item_catalog::{ItemCatalog, ItemCatalogEntry, ItemCategory, level_band};

        let mut g = crate::new_game(false);
        g.world.now = 10_000;
        g.player_level = 1;
        let spot = [5.0, 0.0, 5.0];
        g.interactables.push(play::interact::Interactable {
            id: 42_000,
            name: "Desh Deposit".into(),
            record: "plc.gathering.scavenging.desh".into(),
            kind: play::interact::InteractableKind::MissionObject,
            position: spot,
            bounds: None,
            reach_m: 4.0,
            channel_ms: 2_000,
            restricted: false,
            phased_out: false,
            closed: false,
            collider_index: None,
            destroys: false,
            use_ability: None,
        });

        let mut items = ItemCatalog::default();
        items.insert_entry(ItemCatalogEntry {
            id: 8001,
            fqn: "itm.craft.scavenging.desh".into(),
            level: 4,
            quality: 2,
            binding_rule: 0,
            value: 10,
            slot_types: Vec::new(),
            armor_spec: None,
            weapon_spec: None,
            appearance_spec: None,
            icon: String::new(),
            category: Some(ItemCategory::CraftingMat),
            level_band: level_band(4),
            world_drop_eligible: true,
        });

        let dir = std::env::temp_dir().join(format!("openhero_gather_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut runtime = GatheringRuntime {
            rules_loaded: true,
            rules: CraftingRules::default(),
            ..Default::default()
        };

        let granted = harvest_gathering_node(
            &mut g,
            &mut runtime,
            42_000,
            spot,
            CrewSkill::Scavenging,
            Some(&dir),
            "hero_1",
            &items,
            None,
        );

        assert!((2..=6).contains(&granted.len()));
        assert!(g.interactables[0].restricted);
        assert!(g.destroyed_objects.contains(&42_000));
        assert!(g.destroyed_spots.contains(&spot));

        let saved = CraftingState::load(&dir, "hero_1").unwrap();
        assert_eq!(saved.skill_level(CrewSkill::Scavenging), 1);
        let _ = std::fs::remove_dir_all(&dir);

        // Before 180s elapses, node stays hidden.
        g.world.now = 10_000 + 179_000;
        tick_gathering_respawns(&mut g, &mut runtime);
        assert!(g.interactables[0].restricted);
        assert!(g.destroyed_objects.contains(&42_000));

        // After 180s elapses, node respawns and becomes usable again.
        g.world.now = 10_000 + 180_000;
        tick_gathering_respawns(&mut g, &mut runtime);
        assert!(!g.interactables[0].restricted);
        assert!(!g.destroyed_objects.contains(&42_000));
        assert!(!g.destroyed_spots.contains(&spot));
    }

    #[test]
    fn mailbox_interaction_keeps_the_letters_scripts_delivered() {
        let mut g = crate::new_game(false);
        g.world.now = 5_000;

        let dir = std::env::temp_dir().join(format!("openhero_mail_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut inbox = swtor_story::mail::MailInbox::default();
        inbox.deliver_script_letter("mail.a", Default::default(), 5);
        inbox.save(&dir, "hero_1").unwrap();

        interact_mailbox(&mut g, Some(&dir), "hero_1", None);

        let loaded = swtor_story::mail::MailInbox::load(&dir, "hero_1").unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(loaded.messages.len(), 1);
    }

    #[test]
    fn sync_hydra_placeable_states_opens_esseles_lounge_door_from_phase_state() {
        let mut g = crate::new_game(false);
        let record =
            "plc.location.flashpoint.republic.act_one.capital.object.repship_smalldoor_lounge";
        g.interactables.push(play::interact::Interactable {
            id: 1,
            name: "repship_smalldoor_lounge".into(),
            record: record.into(),
            kind: play::interact::InteractableKind::Door,
            position: [-68.0, -49.8, 113.0],
            bounds: None,
            reach_m: 4.0,
            channel_ms: 0,
            restricted: true,
            phased_out: false,
            closed: true,
            collider_index: None,
            destroys: false,
            use_ability: None,
        });
        let mut walk = Walk::default();
        let mut phase_state = openhero_state::phases::PhaseState::default();
        phase_state.set_placeable_state(record, "Off");

        sync_hydra_placeable_states(&mut g, &mut walk, None, None, Some(&phase_state));

        assert!(!g.interactables[0].closed);
        assert!(!g.interactables[0].restricted);
    }

    #[test]
    fn enemy_combat_barks_emit_for_aggro_hit_and_death() {
        let mut world = World::default();
        let foe_id = EntityId(42);
        let mut foe = sim::Unit::new(foe_id, 100, [100, 0, 200], false);
        foe.in_combat = true;
        world.units.push(foe);

        world.events.push(Event::Hit {
            by: PLAYER,
            on: foe_id,
            ability: play::AbilityId(1),
            amount: 10,
            critical: false,
            shielded: false,
            absorbed: 0,
            periodic: false,
        });
        world.events.push(Event::Hit {
            by: PLAYER,
            on: foe_id,
            ability: play::AbilityId(2),
            amount: 25,
            critical: false,
            shielded: false,
            absorbed: 0,
            periodic: false,
        });
        world.events.push(Event::Hit {
            by: PLAYER,
            on: foe_id,
            ability: play::AbilityId(3),
            amount: 30,
            critical: true,
            shielded: false,
            absorbed: 0,
            periodic: false,
        });
        world.events.push(Event::Died { who: foe_id });

        let mut engaged = std::collections::HashSet::new();
        let mut queue = viewer_bodies::fx::FxSoundQueue::default();
        emit_enemy_combat_barks(&world, &mut engaged, &mut queue);

        let events: Vec<&str> = queue.0.iter().map(|ev| ev.start_event.as_str()).collect();
        assert_eq!(
            events,
            vec![
                "Play_voc_AttackAggro",
                "Play_voc_PainLight",
                "Play_voc_PainNormal",
                "Play_voc_PainCritical",
                "Play_voc_DeathMedium",
            ]
        );
        assert!(queue.0.iter().all(|ev| ev.source_entity == Some(foe_id)));
    }
}

/// The action style's controls, without a window.
#[cfg(test)]
mod action_control_tests {
    use super::*;
    use play::CoverPoint;
    use play::weapon_feel::WeaponFeel;

    const FOE: EntityId = EntityId(900);
    const BLADE: AbilityId = AbilityId(9_001);
    const GUN: AbilityId = AbilityId(9_002);
    const BOMB: AbilityId = AbilityId(9_003);

    /// The action camera with every rule on, and an enemy 6 m ahead.
    fn game(basic: AbilityId) -> Game {
        let mut g = crate::new_game(false);
        g.style = CombatStyle::Action;
        g.menu.gameplay = input::options::Gameplay::default();
        g.menu.gameplay.ability_wheel = true;
        g.menu.gameplay.action_double_tap_dodge = true;
        g.rig.mode = Mode::Action;
        g.rig.cursor_free = false;
        g.rig.cursor_released = false;
        g.rig.yaw = 0.0;
        g.rig.pitch = 0.0;
        g.world.set_rules(sim::Rules::all_extras());
        g.world.units.retain(|u| u.id == PLAYER);
        g.world.auras.clear();
        g.world
            .abilities
            .push(sim::AbilityDef::instant(BLADE, 100, 400));
        let mut gun = sim::AbilityDef::instant(GUN, 100, 3_000);
        gun.attack = sim::resolve::Attack::Ranged;
        g.world.abilities.push(gun);
        let mut bomb = sim::AbilityDef::instant(BOMB, 100, 3_000);
        bomb.target_rule = sim::TargetRule::GroundAoE;
        g.world.abilities.push(bomb);
        let at = g.world.unit(PLAYER).unwrap().position;
        let foe = sim::Unit::new(FOE, 1_000_000, [at[0], at[1] + 600, at[2]], true);
        g.world.units.push(foe);
        g.basic = basic;
        g.soft = Default::default();
        g.queued.clear();
        sync_weapon_style(&mut g);
        g
    }

    fn me(g: &mut Game) -> &mut sim::Unit {
        g.world.units.iter_mut().find(|u| u.id == PLAYER).unwrap()
    }

    fn frame(pressed: &[Action], released: &[Action], held: &[Action]) -> Frame {
        let mut f = Frame {
            pressed: pressed.to_vec(),
            released: released.to_vec(),
            ..default()
        };
        for a in held {
            f.held.insert(*a);
        }
        f
    }

    /// What one frame of input asks the sim for.
    fn asks(g: &mut Game, f: &Frame) -> Vec<Intent> {
        g.queued.clear();
        act(g, f);
        std::mem::take(&mut g.queued)
    }

    fn down(a: Action) -> Frame {
        frame(&[a], &[], &[a])
    }

    #[test]
    fn a_harmless_ability_of_an_absent_character_does_not_land_on_the_player() {
        let g = game(BLADE);
        let mut def = g.world.ability(BLADE).expect("the blade").clone();
        def.damage = 0;
        let on = |name: &str| resolve_hydra_ability_actors(&g, &def, Some(name));
        assert_eq!(on("npc.test.holo"), None);
        assert_eq!(on("plc.test.console"), Some((PLAYER, PLAYER)));
        assert_eq!(on("player"), Some((PLAYER, PLAYER)));
    }

    #[test]
    fn only_a_blocked_melee_blow_clashes_as_the_weapons_meet() {
        let mut g = game(BLADE);
        let blocked = |ability| Event::Blocked {
            by: EntityId(2),
            on: PLAYER,
            ability,
            amount: 1,
            perfect: false,
        };
        g.world.rules.block = true;
        assert!(clashes_later(&g.world, &blocked(BLADE)));
        assert!(!clashes_later(&g.world, &blocked(GUN)));
        g.world.rules.block = false;
        assert!(!clashes_later(&g.world, &blocked(BLADE)));
    }

    #[test]
    fn a_blocked_bolt_shows_as_deflected_only_by_a_lightsaber() {
        let mut g = game(BLADE);
        for (blade, ability, result) in [
            (sim::Blade::Lightsaber, GUN, 53),
            (sim::Blade::Lightsaber, BLADE, 1),
            (sim::Blade::Melee, GUN, 31),
            (sim::Blade::Melee, BLADE, 1),
        ] {
            me(&mut g).blade = blade;
            let shown = blocked_result(&g.world, PLAYER, ability);
            assert_eq!(shown, result, "{blade:?} {ability:?}");
        }
    }

    #[test]
    fn a_melee_character_blocks_and_a_ranged_one_aims() {
        let mut g = game(BLADE);
        assert_eq!(asks(&mut g, &down(Action::Block)), [Intent::Block(true)]);
        g.world.set_rules(sim::Rules::default());
        assert!(asks(&mut g, &down(Action::Block)).is_empty());

        let mut g = game(GUN);
        g.world.set_rules(sim::Rules::default());
        assert_eq!(asks(&mut g, &down(Action::Block)), [Intent::Aim(true)]);
        let up = frame(&[], &[Action::Block], &[]);
        assert_eq!(asks(&mut g, &up), [Intent::Aim(false)]);
    }

    #[test]
    fn one_block_button_up_and_another_down_keeps_the_block() {
        let mut g = game(BLADE);
        let both = frame(&[Action::Block], &[Action::Block], &[Action::Block]);
        assert_eq!(asks(&mut g, &both), [Intent::Block(true)]);
    }

    #[test]
    fn a_click_while_blocking_bashes_only_with_the_rule() {
        let click = frame(&[Action::Attack], &[], &[Action::Attack, Action::Block]);
        let mut g = game(BLADE);
        assert_eq!(asks(&mut g, &click), [Intent::Bash]);
        g.world.rules.bash = false;
        assert!(asks(&mut g, &click).is_empty());
        assert!(!g.repeat.is_held());
        me(&mut g).stunned_until = u64::MAX;
        assert_eq!(asks(&mut g, &click), [Intent::BreakFree]);
        g.world.rules.break_free = false;
        assert!(asks(&mut g, &click).is_empty());
    }

    #[test]
    fn an_early_click_waits_only_with_the_option() {
        let click = frame(&[Action::Attack], &[], &[Action::Attack]);
        let up = frame(&[], &[Action::Attack], &[]);
        for (on, charges) in [(true, true), (true, false), (false, true), (false, false)] {
            let mut g = game(BLADE);
            g.basic = BLADE;
            g.world.rules.light_heavy = charges;
            g.menu.gameplay.action_one_swing_per_press = on;
            g.menu.gameplay.ability_queue_ms = 500;
            if charges {
                // The first tap is a light attack, and the second is too early.
                asks(&mut g, &click);
                assert_eq!(asks(&mut g, &up).len(), 1);
            }
            asks(&mut g, &click);
            assert!(asks(&mut g, &up).is_empty());
            let now = g.world.now;
            assert_eq!(g.repeat.wants_attack(now), on, "{charges}");
            assert!(!g.repeat.wants_attack(now + 501));
            drop_charge(&mut g);
            assert!(!g.repeat.wants_attack(now));
        }
    }

    #[test]
    fn a_click_asks_for_one_swing_only_with_the_option() {
        let click = frame(&[Action::Attack], &[], &[Action::Attack]);
        for (on, one_by_one) in [(true, true), (false, false)] {
            let mut g = game(BLADE);
            g.basic = BLADE;
            g.menu.gameplay.action_one_swing_per_press = on;
            assert_eq!(one_swing_per_press(&g).is_some(), one_by_one);
            let def = g.world.abilities.iter_mut().find(|d| d.id == BLADE);
            let def = def.expect("the blade");
            def.attack = sim::resolve::Attack::Melee;
            def.follow_ups = vec![100, 100];
            // The attack begins next to the enemy.
            let at = g.world.unit(PLAYER).unwrap().position;
            let foe = g.world.units.iter_mut().find(|u| u.id == FOE);
            foe.unwrap().position = [at[0], at[1] + 200, at[2]];
            let one = one_swing_per_press(&g);
            me(&mut g).one_swing_at_a_time = one;
            me(&mut g).stats.accuracy = 10_000;
            let aim = Aim::Target(FOE);
            g.world.step(&[(
                PLAYER,
                Intent::LightAttack {
                    ability: BLADE,
                    aim,
                },
            )]);
            assert_eq!(g.world.has_waiting_swings(PLAYER), one_by_one);
            // The next click asks for a swing and does not charge.
            assert!(asks(&mut g, &click).is_empty());
            assert_eq!(g.repeat.is_held(), one_by_one);
        }
    }

    #[test]
    fn a_click_fires_one_shot_only_with_its_own_option() {
        let mut g = game(GUN);
        assert!(g.menu.gameplay.action_one_swing_per_press);
        assert_eq!(one_swing_per_press(&g), None, "that option is for melee");
        g.menu.gameplay.action_one_shot_per_press = true;
        assert_eq!(one_swing_per_press(&g), Some(GUN));
        let gun = g.world.abilities.iter_mut().find(|d| d.id == GUN).unwrap();
        gun.follow_ups = vec![100, 100];
        me(&mut g).one_swing_at_a_time = Some(GUN);
        let aim = Aim::Target(FOE);
        g.world
            .step(&[(PLAYER, Intent::LightAttack { ability: GUN, aim })]);
        assert!(g.world.has_waiting_swings(PLAYER));
        assert_eq!(player_shots(&g.world, None), [GUN]);
        // The next click asks for a shot and does not charge.
        let click = frame(&[Action::Attack], &[], &[Action::Attack]);
        assert!(asks(&mut g, &click).is_empty());
        assert!(g.repeat.is_held() && !g.attack_charge.is_pressed());
        while !g.world.can_fire_next_shot(PLAYER, aim) {
            assert!(g.world.has_waiting_swings(PLAYER));
            g.world.step(&[]);
        }
        g.world.step(&[(PLAYER, Intent::NextShot { aim })]);
        assert_eq!(player_shots(&g.world, None), [GUN], "each shot kicks");
        // A melee attack still follows the melee option.
        g.basic = BLADE;
        assert_eq!(one_swing_per_press(&g), Some(BLADE));
        g.rig.mode = Mode::Classic;
        assert_eq!(one_swing_per_press(&g), None);
    }

    #[test]
    fn the_attack_starts_when_the_block_ends() {
        let mut g = game(BLADE);
        g.world.rules.light_heavy = false;
        let up = frame(&[], &[Action::Block], &[Action::Attack]);
        assert_eq!(asks(&mut g, &up), [Intent::Block(false)]);
        assert!(g.repeat.is_held());
    }

    #[test]
    fn the_keys_of_rules_that_are_off() {
        let mut g = game(BLADE);
        g.world.set_rules(sim::Rules::default());
        for key in [Action::Dodge, Action::Bash, Action::BreakFree] {
            assert!(asks(&mut g, &down(key)).is_empty(), "{key:?}");
        }
        let jump = frame(&[Action::Jump], &[], &[Action::Jump, Action::Block]);
        assert_eq!(asks(&mut g, &jump), [Intent::Jump]);
        // SWTOR's own sprint switch stays.
        let was = g.sprinting;
        assert!(asks(&mut g, &down(Action::Sprint)).is_empty());
        assert_ne!(g.sprinting, was);

        g.world.set_rules(sim::Rules::all_extras());
        assert!(matches!(asks(&mut g, &jump)[..], [Intent::Dodge { .. }]));
        assert_eq!(asks(&mut g, &down(Action::Sprint)), [Intent::Sprint(true)]);
    }

    #[test]
    fn letting_go_ends_everything_that_is_held() {
        let mut g = game(GUN);
        g.queued = vec![Intent::Aim(true), Intent::Jump];
        g.repeat.press();
        g.frame.held.insert(Action::Block);
        let unit = me(&mut g);
        unit.aiming = true;
        unit.action_sprinting = true;
        unit.heavy_charge_started_at = Some(0);
        let_go(&mut g);
        assert_eq!(g.queued, [Intent::Jump]);
        assert!(!g.repeat.is_held() && !g.frame.held.contains(&Action::Block));
        let unit = me(&mut g);
        assert!(!unit.aiming && !unit.action_sprinting);
        assert!(unit.heavy_charge_started_at.is_none());
    }

    #[test]
    fn a_free_cursor_ends_the_aim_and_takes_the_clicks() {
        let mut g = game(GUN);
        me(&mut g).aiming = true;
        assert!(!click_is_taken(&g, MouseButton::Left));
        act(&mut g, &down(Action::FreeCursor));
        assert!(g.rig.cursor_free && !me(&mut g).aiming);
        assert!(click_is_taken(&g, MouseButton::Left));
    }

    #[test]
    fn a_click_that_places_an_ability_does_nothing_else() {
        let mut g = game(GUN);
        g.ground_aim = Some(BOMB);
        assert!(click_is_taken(&g, MouseButton::Left));
        assert!(click_is_taken(&g, MouseButton::Right));
        assert!(!click_is_taken(&g, MouseButton::Middle));
        g.style = CombatStyle::Classic;
        g.rig.mode = Mode::Classic;
        assert!(!click_is_taken(&g, MouseButton::Left));
    }

    #[test]
    fn a_held_button_aims_again_after_a_stun_and_blocks_only_then() {
        let mut busy = false;
        let mut g = game(GUN);
        g.frame.held.insert(Action::Block);
        assert_eq!(hold_guard(&g, &mut busy), Some(Intent::Aim(true)));
        me(&mut g).aiming = true;
        assert_eq!(hold_guard(&g, &mut busy), None);

        let mut g = game(BLADE);
        g.frame.held.insert(Action::Block);
        // A block that broke does not come back by itself.
        assert_eq!(hold_guard(&g, &mut busy), None);
        me(&mut g).stunned_until = u64::MAX;
        assert_eq!(hold_guard(&g, &mut busy), None);
        me(&mut g).stunned_until = 0;
        assert_eq!(hold_guard(&g, &mut busy), Some(Intent::Block(true)));
        assert_eq!(hold_guard(&g, &mut busy), None);
    }

    #[test]
    fn a_new_weapon_ends_the_other_kinds_stance() {
        let mut g = game(GUN);
        assert!(me(&mut g).ranged_style);
        me(&mut g).aiming = true;
        g.basic = BLADE;
        sync_weapon_style(&mut g);
        assert_eq!(g.weapon_feel, WeaponFeel::Melee);
        assert!(!me(&mut g).ranged_style && !me(&mut g).aiming);
    }

    #[test]
    fn the_feel_follows_the_weapon_and_the_attack() {
        use swtor_combat_data::arsenal::Weapon;
        let g = game(GUN);
        let (blade, gun) = (g.world.ability(BLADE), g.world.ability(GUN));
        let feel = weapon_feel;
        assert_eq!(feel(Weapon::SniperRifle, gun), WeaponFeel::Sniper);
        assert_eq!(feel(Weapon::DualBlasterPistols, gun), WeaponFeel::Pistol);
        assert_eq!(feel(Weapon::AssaultCannon, gun), WeaponFeel::Cannon);
        assert_eq!(feel(Weapon::SniperRifle, blade), WeaponFeel::Melee);
        assert_eq!(feel(Weapon::SniperRifle, None), WeaponFeel::Melee);
        let mut force = gun.unwrap().clone();
        force.attack = sim::resolve::Attack::Force;
        assert_eq!(feel(Weapon::Lightsaber, Some(&force)), WeaponFeel::Caster);
    }

    #[test]
    fn the_target_keys_lock_in_the_action_camera() {
        let mut g = game(BLADE);
        asks(&mut g, &down(Action::TargetNext));
        assert_eq!((g.soft.current, g.soft.locked), (Some(FOE), true));
        asks(&mut g, &down(Action::LockTarget));
        assert!(!g.soft.locked);

        let mut g = game(BLADE);
        g.style = CombatStyle::Classic;
        g.rig.mode = Mode::Classic;
        asks(&mut g, &down(Action::TargetNext));
        assert_eq!((g.soft.current, g.soft.locked), (Some(FOE), false));
    }

    #[test]
    fn ground_abilities_go_on_the_target_with_the_option() {
        let mut g = game(GUN);
        g.soft.current = Some(FOE);
        g.menu.gameplay.action_ground_on_target = false;
        assert!(ground_on_target(&g, BOMB).is_none());
        g.menu.gameplay.action_ground_on_target = true;
        press(&mut g, Press::Ability(BOMB));
        let placed = |i: &Intent| {
            matches!(
                i,
                Intent::Use {
                    ability: BOMB,
                    aim: Aim::Ground(_)
                }
            )
        };
        assert!(g.queued.iter().any(placed));
        assert!(g.ground_aim.is_none());
        // Too far away, so the player places it.
        g.world
            .units
            .iter_mut()
            .find(|u| u.id == FOE)
            .unwrap()
            .position[1] += 9_000;
        assert!(ground_on_target(&g, BOMB).is_none());
    }

    #[test]
    fn the_head_is_reported_before_the_attack_and_only_on_a_change() {
        let mut g = game(GUN);
        let mut seen = (g.world.now, 1);
        g.queued = vec![Intent::Jump, Intent::Bash];
        report_head_aim(&mut g, Some(FOE), &mut seen);
        let wanted = [Intent::Jump, Intent::HeadAim(Some(FOE)), Intent::Bash];
        assert_eq!(g.queued, wanted);
        report_head_aim(&mut g, Some(FOE), &mut seen);
        assert_eq!(g.queued, wanted);
        // The sim took those, and a step passed.
        g.queued = vec![Intent::Bash];
        me(&mut g).head_aim = Some(FOE);
        g.world.now += 25;
        report_head_aim(&mut g, None, &mut seen);
        assert_eq!(g.queued, [Intent::HeadAim(None), Intent::Bash]);
    }

    #[test]
    fn the_crosshair_has_to_pass_close_to_the_head() {
        let head = Vec3::new(0.1, 0.0, -10.0);
        let near = |radius| ray_near(Vec3::ZERO, Vec3::NEG_Z, head, radius);
        assert!(near(HEAD_RADIUS_M) && !near(0.05));
        // A head behind the camera does not count.
        assert!(!ray_near(Vec3::ZERO, Vec3::Z, head, HEAD_RADIUS_M));
    }

    #[test]
    fn the_cover_key_goes_to_the_mark() {
        let mut g = game(GUN);
        let cover = |order| vec![Intent::Cover(order)];
        let key = down(Action::TakeCover);
        me(&mut g).can_take_cover = true;
        assert_eq!(asks(&mut g, &key), cover(CoverOrder::Crouch));
        me(&mut g).in_cover = true;
        assert_eq!(asks(&mut g, &key), cover(CoverOrder::Leave));
        g.cover_mark = Some(3);
        assert_eq!(asks(&mut g, &key), cover(CoverOrder::Take(3)));
        g.rig.mode = Mode::Classic;
        assert_eq!(asks(&mut g, &key), cover(CoverOrder::Toggle));
    }

    #[test]
    fn the_mark_stays_through_the_cooldown() {
        let mut g = game(GUN);
        let at = me(&mut g).position;
        g.world.set_cover_points(vec![CoverPoint {
            position: [at[0], at[1] + 600, at[2]],
            facing_deg: 0,
            half_length_cm: 50,
            height_cm: 100,
        }]);
        let eye = [at[0] as f32, at[1] as f32 - 200.0, at[2] as f32 + 50.0];
        assert_eq!(marked_cover(&mut g, eye), None, "this class rolls to none");
        me(&mut g).can_take_cover = true;
        me(&mut g).cover_ready_at = 99_000;
        assert_eq!(marked_cover(&mut g, eye), Some(0));
        assert_eq!(me(&mut g).cover_ready_at, 99_000);
        me(&mut g).cover_point = Some(0);
        assert_eq!(marked_cover(&mut g, eye), None, "already there");
        me(&mut g).cover_point = None;
        g.rig.cursor_free = true;
        assert_eq!(marked_cover(&mut g, eye), None);
    }

    #[test]
    fn keys_held_during_the_roll_do_not_leave_the_spot() {
        let mut g = game(GUN);
        let mut hold = CoverHold::default();
        g.autorun = true;
        g.movement = (0.0, 1.0);
        hold.step(&mut g);
        assert_eq!(g.movement, (0.0, 1.0));
        me(&mut g).in_cover = true;
        me(&mut g).cover_point = Some(0);
        hold.step(&mut g);
        assert_eq!(g.movement, (0.0, 0.0));
        assert!(!g.autorun);
        // Let go, then a new step.
        hold.step(&mut g);
        g.movement = (1.0, 0.0);
        hold.step(&mut g);
        assert_eq!(g.movement, (1.0, 0.0));
    }

    #[test]
    fn the_body_faces_the_way_its_cover_does_until_it_aims() {
        let mut g = game(GUN);
        assert!(cover_yaw(&g).is_none());
        let unit = me(&mut g);
        unit.in_cover = true;
        unit.cover_facing_deg = Some(90);
        unit.gcd_until = 0;
        let yaw = cover_yaw(&g).unwrap();
        assert!((yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-4);
        me(&mut g).aiming = true;
        assert!(cover_yaw(&g).is_none());
        // The short way round, and no further than asked.
        let near = turn_toward(6.2, 0.1, 0.05);
        assert!((near - 6.25).abs() < 1e-4);
        assert!((turn_toward(6.2, 0.1, 1.0) - 0.1).abs() < 1e-4);
    }

    #[test]
    fn a_shot_shows_recoil_and_leaves_the_aim_alone() {
        let mut g = game(GUN);
        g.weapon_feel = WeaponFeel::Sniper;
        let aimed = (g.rig.yaw, g.rig.pitch);
        show_recoil(&mut g, &[BLADE]);
        assert_eq!(g.reticle_bloom, 0.0);
        show_recoil(&mut g, &[GUN]);
        assert!(g.reticle_bloom > 0.0 && g.action_camera_shake > 0.0);
        for _ in 0..20 {
            show_recoil(&mut g, &[GUN]);
        }
        assert!(g.reticle_bloom <= BLOOM_MAX);
        assert_eq!((g.rig.yaw, g.rig.pitch), aimed);
    }

    #[test]
    fn aiming_zooms_and_gives_the_distance_back() {
        let mut g = game(GUN);
        g.weapon_feel = WeaponFeel::Sniper;
        // No rule has to be on.
        g.world.set_rules(sim::Rules::default());
        let walk = Walk::default();
        let (distance, chosen) = (g.rig.distance, g.zoom_target);
        let zoomed = distance * g.weapon_feel.values().aim_boom_scale;
        me(&mut g).aiming = true;
        for _ in 0..120 {
            ease_aim_zoom(&mut g, &walk, 1.0 / 60.0);
        }
        assert!(zoomed < distance && (g.rig.distance - zoomed).abs() < 1e-2);
        assert_eq!(g.zoom_target, chosen);
        me(&mut g).aiming = false;
        for _ in 0..120 {
            ease_aim_zoom(&mut g, &walk, 1.0 / 60.0);
        }
        assert!((g.rig.distance - distance).abs() < 1e-2);
    }

    #[test]
    fn the_zoom_keeps_the_crosshair_and_the_shots_on_the_same_place() {
        const DT: f32 = 1.0 / 60.0;
        let walk = Walk::default();
        for (chosen, offset, left) in [
            (6.5, 0.55, false),
            // The sniper's zoom used to go into the character from here.
            (3.0, 0.55, false),
            (1.5, 0.55, true),
            (6.5, 0.2, true),
            (3.0, 0.0, false),
        ] {
            let mut g = game(GUN);
            g.weapon_feel = WeaponFeel::Sniper;
            g.world.units.retain(|u| u.id == PLAYER);
            me(&mut g).position = [0, 0, 0];
            g.menu.gameplay.action_shoulder_offset = offset;
            g.menu.gameplay.action_shoulder_left = left;
            (g.rig.yaw, g.rig.pitch) = (0.4, -0.1);
            (g.rig.distance, g.zoom_target) = (chosen, chosen);
            for _ in 0..200 {
                ease_shoulder(&mut g, DT);
            }
            let shoulder = g.rig.shoulder;
            let case = format!("{chosen} m, {offset} m to the side");
            // The floor of the practice arena, some way ahead.
            let place = crosshair(&g, &walk).expect("the crosshair").point;
            assert!(place.y.abs() < 1e-3 && place.length() > 10.0, "{place:?}");
            for aiming in [true, false] {
                me(&mut g).aiming = aiming;
                for _ in 0..120 {
                    ease_shoulder(&mut g, DT);
                    g.crosshair = crosshair(&g, &walk);
                    ease_aim_zoom(&mut g, &walk, DT);
                    let (eye, dir) = crosshair_ray(&g, &walk);
                    let to = place - eye;
                    let off = (to - dir * to.dot(dir)).length();
                    assert!(off < 0.02, "{case}: {off} m off");
                    let shot = shot_point(&g, &walk, g.rig.forward(), 100.0);
                    // The floor is seen at a flat angle, so this is less exact.
                    assert!(shot.point.distance(place) < 0.3, "{case}: {shot:?}");
                }
                if aiming {
                    let side = g.rig.shoulder.abs();
                    assert!(side > play::camera::AIM_SHOULDER - 1e-3, "{case}: {side}");
                }
            }
            assert!((g.rig.shoulder - shoulder).abs() < 1e-3, "{case}");
            assert!((g.rig.distance - chosen).abs() < 1e-3, "{case}");
        }
    }

    /// A game with the front and the back bar, and this many abilities on the
    /// quickbar. The third one hits an area, the sixth one is a defence, and
    /// the others are attacks.
    fn two_bars(places: u64) -> Game {
        let mut g = game(BLADE);
        g.menu.gameplay.action_bar_style = input::options::ActionBarStyle::EsoDual5Plus1;
        g.bar = (1..=places).map(|n| AbilityId(9_100 + n)).collect();
        for (i, id) in g.bar.clone().into_iter().enumerate() {
            let mut def = sim::AbilityDef::instant(id, 100, 400);
            match i {
                2 => {
                    def.aoe = sim::AoE::Sphere {
                        radius_cm: 500,
                        max_targets: 8,
                    }
                }
                5 => (def.damage, def.cooldown) = (0, 20_000),
                _ => {}
            }
            g.world.abilities.push(def);
        }
        g
    }

    /// The place on the quickbar, counted from 1, of the ability that this
    /// input uses.
    fn place_used(g: &mut Game, f: &Frame) -> Option<usize> {
        g.queue = default();
        let used = asks(g, f).into_iter().find_map(|intent| match intent {
            Intent::Use { ability, .. } => Some(ability),
            _ => None,
        })?;
        g.bar.iter().position(|id| *id == used).map(|i| i + 1)
    }

    fn slot(number: u8) -> Action {
        Action::Slot {
            bar: 0,
            slot: number - 1,
        }
    }

    #[test]
    fn a_slot_uses_the_ability_that_the_quickbar_shows_there() {
        let mut g = two_bars(12);
        let front = [1, 2, 3, 4, 5, 6];
        let used = front.map(|n| place_used(&mut g, &down(slot(n))));
        assert_eq!(used, front.map(|n| Some(n.into())));
        assert_eq!(place_used(&mut g, &down(Action::Rotation)), Some(6));

        // The same six are places 7 to 12 on the back bar.
        asks(&mut g, &down(Action::BarSwap));
        let used = front.map(|n| place_used(&mut g, &down(slot(n))));
        assert_eq!(used, front.map(|n| Some(usize::from(n) + 6)));
        assert_eq!(place_used(&mut g, &down(Action::Rotation)), Some(12));
        // The other six have no second meaning.
        assert_eq!(place_used(&mut g, &down(slot(9))), Some(9));
    }

    #[test]
    fn a_bar_swap_needs_a_back_bar_with_something_on_it() {
        let mut g = two_bars(6);
        asks(&mut g, &down(Action::BarSwap));
        assert_eq!(place_used(&mut g, &down(slot(5))), Some(5));

        // The full bars have no back bar. A swap does nothing there, and it
        // does not show up later with the two bars either.
        use input::options::ActionBarStyle;
        let mut g = two_bars(12);
        g.menu.gameplay.action_bar_style = ActionBarStyle::FullSwtor;
        asks(&mut g, &down(Action::BarSwap));
        assert_eq!(place_used(&mut g, &down(slot(5))), Some(5));
        g.menu.gameplay.action_bar_style = ActionBarStyle::EsoDual5Plus1;
        assert_eq!(place_used(&mut g, &down(slot(5))), Some(5));
    }

    #[test]
    fn only_the_two_bumpers_together_are_slot_6() {
        use input::PadButton::{LeftBumper as L1, LeftTrigger as L2, RightBumper as R1};
        // Each button goes down while the ones before it are held. L1 can also
        // have a hold, and waits for that.
        let places = |buttons: [(input::PadButton, u8); 2], hold: bool| {
            let mut g = two_bars(6);
            let mut pad = input::Profile::gamepad_action();
            pad.binds.retain(|_, a| *a != Action::AbilityWheel);
            pad.binds.retain(|_, a| *a != Action::WindowRing);
            if hold {
                let held = input::Source::PadHold(L1);
                pad.bind(held, Modifiers::NONE, Action::WindowRing);
            }
            for (button, number) in buttons {
                pad.bind(input::Source::Pad(button), Modifiers::NONE, slot(number));
            }
            g.mapper = input::Mapper::new(vec![pad]);
            let used = buttons.map(|(button, _)| {
                g.mapper.press(input::Source::Pad(button));
                let f = g.mapper.finish(0.016);
                place_used(&mut g, &f)
            });
            // What comes of the two when they are let go.
            for (button, _) in buttons {
                g.mapper.release(input::Source::Pad(button));
            }
            let f = g.mapper.finish(0.016);
            (used, place_used(&mut g, &f))
        };
        let at_once = [
            ([(L1, 4), (L2, 5)], [Some(4), Some(5)]),
            ([(L2, 5), (L1, 4)], [Some(5), Some(4)]),
            ([(L1, 4), (R1, 5)], [Some(4), Some(6)]),
            ([(R1, 4), (L1, 5)], [Some(4), Some(6)]),
        ];
        for (buttons, used) in at_once {
            assert_eq!(places(buttons, false), (used, None));
        }
        let waits = [
            ([(L1, 4), (L2, 5)], ([None, Some(5)], Some(4))),
            ([(L1, 4), (R1, 5)], ([None, Some(6)], None)),
            ([(R1, 4), (L1, 5)], ([Some(4), Some(6)], None)),
        ];
        for (buttons, used) in waits {
            assert_eq!(places(buttons, true), used);
        }
    }

    #[test]
    fn the_shown_quickbar_lights_up_the_place_that_is_used() {
        let mut g = two_bars(12);
        asks(&mut g, &down(slot(2)));
        assert_eq!(g.bar_keys, [(2, true)]);
        asks(&mut g, &down(Action::BarSwap));
        asks(&mut g, &down(slot(2)));
        assert_eq!(g.bar_keys, [(8, true)]);
        asks(&mut g, &frame(&[], &[slot(2)], &[]));
        assert!(g.bar_keys.contains(&(8, false)));
    }

    #[test]
    fn the_wheel_opens_with_its_option_and_holds_the_rest_back() {
        let mut g = game(GUN);
        g.bar = vec![GUN];
        g.menu.gameplay.ability_wheel = false;
        act(&mut g, &down(Action::AbilityWheel));
        assert!(!g.ability_wheel.open);

        g.menu.gameplay.ability_wheel = true;
        act(&mut g, &down(Action::AbilityWheel));
        assert!(g.ability_wheel.open);
        let slot = Action::Slot { bar: 0, slot: 0 };
        let mut f = frame(&[slot, Action::Attack], &[], &[Action::AbilityWheel]);
        f.look = (1.0, 0.5);
        assert!(asks(&mut g, &f).is_empty());
        assert!(!g.repeat.is_held() && !g.attack_charge.is_charging());
        assert_eq!((g.rig.yaw, g.rig.pitch), (0.0, 0.0));
        assert!(click_is_taken(&g, MouseButton::Left));

        g.ability_wheel.set_entries(vec![1], vec![0]);
        g.ability_wheel.point(0.0, -0.3);
        act(&mut g, &frame(&[], &[Action::AbilityWheel], &[]));
        assert!(!g.ability_wheel.open);
        assert_eq!(g.ability_wheel.chosen, Some((0, None)));
    }

    #[test]
    fn quick_keys_use_the_wheel_while_it_is_turned_on() {
        use input::options::ActionBarStyle;
        use sim::consumables::ConsumableKind;
        for style in [ActionBarStyle::EsoDual5Plus1, ActionBarStyle::FullSwtor] {
            let mut g = two_bars(12);
            g.menu.gameplay.action_bar_style = style;
            g.menu.gameplay.ability_wheel = true;
            let on_bar = |n: u64| WheelSlot::Ability(AbilityId(9_100 + n));
            g.wheel_places.now = vec![
                on_bar(5),
                WheelSlot::Items(ConsumableKind::Medpac),
                on_bar(2),
                on_bar(9),
                on_bar(7),
            ];
            // The wheel does not have to be open.
            assert!(!g.ability_wheel.open);
            let used = [1, 2, 3, 4, 6].map(|n| place_used(&mut g, &down(slot(n))));
            assert_eq!(used, [Some(5), None, Some(2), Some(9), None], "{style:?}");
            assert_eq!(g.wheel_places.asked, [ConsumableKind::Medpac]);
            // The first slot of a gamepad's second bar is the fifth quick key.
            let second = Action::Slot { bar: 1, slot: 0 };
            assert_eq!(place_used(&mut g, &down(second)), Some(7));

            g.menu.gameplay.ability_wheel = false;
            assert_eq!(place_used(&mut g, &down(slot(1))), Some(1));
        }
    }

    #[test]
    fn a_click_of_the_right_stick_in_the_open_wheel_opens_its_edit_mode() {
        use GamepadButton as B;
        // Without the open wheel the click does what it is set to.
        let mut app = input_app(with_keys(game(BLADE), input::Profile::keyboard_action()));
        pad_frame(&mut app, 16, &[B::RightThumb], &[]);
        assert_eq!(input_game(&app).frame.pressed, [Action::LockTarget]);
        pad_frame(&mut app, 16, &[], &[B::RightThumb]);

        pad_frame(&mut app, 16, &[B::LeftTrigger], &[]);
        pad_frame(&mut app, 16, &[B::RightTrigger], &[]);
        assert!(input_game(&app).ability_wheel.open);
        pad_frame(&mut app, 16, &[B::RightThumb], &[]);
        let g = input_game(&app);
        assert!(!g.frame.pressed.contains(&Action::LockTarget));
        assert!(g.wheel_places.edit_asked && !g.ability_wheel.open);
        // The button that held the wheel open is still down. Letting it go
        // uses nothing.
        pad_frame(&mut app, 16, &[], &[B::RightThumb, B::RightTrigger]);
        let g = input_game(&app);
        assert!(g.ability_wheel.chosen.is_none() && !g.ability_wheel.open);
        assert!(g.frame.pressed.is_empty());
    }

    #[test]
    fn a_window_or_a_stun_closes_the_wheel_without_a_choice() {
        let mut g = game(GUN);
        for style in [
            CombatStyle::Classic,
            CombatStyle::Tactical,
            CombatStyle::Action,
        ] {
            g.style = style;
            assert!(wheel_allowed(&g));
        }
        act(&mut g, &down(Action::AbilityWheel));
        g.ability_wheel.set_entries(vec![1], vec![0]);
        g.ability_wheel.point(0.0, -0.3);
        me(&mut g).stunned_until = u64::MAX;
        assert!(!wheel_allowed(&g));
        act(&mut g, &frame(&[], &[Action::AbilityWheel], &[]));
        assert!(!g.ability_wheel.open && g.ability_wheel.chosen.is_none());
        me(&mut g).stunned_until = 0;
        g.flash_window_open = true;
        assert!(!wheel_allowed(&g));
    }

    /// `g` with the keys of `keys` instead of the ones saved on this machine.
    fn with_keys(mut g: Game, keys: input::Profile) -> Game {
        let pad = input::Profile::gamepad_action();
        g.mapper = input::Mapper::new(vec![keys, pad]);
        g
    }

    /// The program's input system on `g`, without a window.
    fn input_app(g: Game) -> App {
        let mut app = App::new();
        app.insert_resource(g)
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<Assets<Image>>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<AccumulatedMouseMotion>()
            .init_resource::<bevy::input::mouse::AccumulatedMouseScroll>()
            .init_resource::<Time>()
            .init_resource::<Time<Real>>()
            .init_resource::<openhero_state::MenuPadGate>()
            .add_message::<AppExit>();
        app
    }

    /// One frame of input in which the gamepad's buttons in `down` go down
    /// and those in `up` go up.
    fn pad_frame(app: &mut App, ms: u64, down: &[GamepadButton], up: &[GamepadButton]) {
        let world = app.world_mut();
        let mut pads = world.query::<&mut Gamepad>();
        if pads.iter(world).next().is_none() {
            world.spawn(Gamepad::default());
        }
        for mut pad in pads.iter_mut(world) {
            let buttons = pad.digital_mut();
            buttons.clear();
            for b in down {
                buttons.press(*b);
            }
            for b in up {
                buttons.release(*b);
            }
        }
        input_frame(app, ms, &[]);
    }

    /// The travel of the gamepad's analog parts from the next frame on.
    fn pad_travel(app: &mut App, input: impl Into<bevy::input::gamepad::GamepadInput>, to: f32) {
        let input = input.into();
        let world = app.world_mut();
        let mut pads = world.query::<&mut Gamepad>();
        for mut pad in pads.iter_mut(world) {
            pad.analog_mut().set(input, to);
        }
    }

    fn menu_owns_pad(app: &mut App, owns: bool) {
        app.world_mut()
            .resource_mut::<openhero_state::MenuPadGate>()
            .owns_pad = owns;
    }

    fn input_game(app: &App) -> &Game {
        app.world().resource::<Game>()
    }

    #[test]
    fn no_menu_press_reaches_combat_not_even_the_one_that_closes() {
        use GamepadButton as B;
        let mut app = input_app(with_keys(game(BLADE), input::Profile::keyboard_action()));
        pad_frame(&mut app, 16, &[], &[]);
        menu_owns_pad(&mut app, true);
        pad_travel(&mut app, GamepadAxis::LeftStickY, 1.0);
        pad_travel(&mut app, GamepadAxis::RightStickX, 1.0);
        pad_travel(&mut app, B::RightTrigger2, 1.0);
        let all = [B::South, B::East, B::West, B::North, B::LeftTrigger];
        let more = [B::RightTrigger, B::DPadUp, B::DPadDown, B::Select, B::Start];
        for down in [all, more] {
            pad_frame(&mut app, 500, &down, &[]);
            let f = &input_game(&app).frame;
            assert!(f.pressed.is_empty() && f.held.is_empty());
            assert_eq!((f.look, f.modifiers), ((0.0, 0.0), Modifiers::NONE));
            assert!(f.movement.1 > 0.9, "the left stick still walks");
            assert_eq!(f.last_device, Device::Gamepad);
        }
        menu_owns_pad(&mut app, false);
        pad_travel(&mut app, B::RightTrigger2, 0.0);
        pad_frame(&mut app, 500, &[], &[]);
        pad_frame(&mut app, 500, &[], &all);
        pad_frame(&mut app, 500, &[], &more);
        let g = input_game(&app);
        assert!(g.frame.pressed.is_empty() && !g.escape);
        assert!(!g.queued.iter().any(|i| matches!(i, Intent::Use { .. })));
        pad_frame(&mut app, 16, &[B::West], &[]);
        assert_eq!(
            input_game(&app).frame.pressed,
            [Action::Slot { bar: 0, slot: 0 }]
        );
    }

    #[test]
    fn a_menu_that_takes_the_gamepad_drops_what_it_held() {
        use GamepadButton as B;
        let mut app = input_app(with_keys(game(BLADE), input::Profile::keyboard_action()));
        pad_frame(&mut app, 16, &[B::LeftTrigger], &[]);
        pad_travel(&mut app, B::RightTrigger2, 1.0);
        pad_frame(&mut app, 16, &[], &[]);
        let f = &input_game(&app).frame;
        assert!(f.held.contains(&Action::Attack) && f.modifiers.lb);
        app.world_mut().resource_mut::<Game>().queued.clear();
        menu_owns_pad(&mut app, true);
        pad_frame(&mut app, 16, &[], &[]);
        let g = input_game(&app);
        assert!(g.frame.held.is_empty() && !g.frame.modifiers.lb);
        // The attack that was charging does not fire.
        assert!(
            !g.queued
                .iter()
                .any(|i| matches!(i, Intent::LightAttack { .. } | Intent::HeavyAttack { .. }))
        );
        // Both are still down when the menu closes, and mean nothing.
        menu_owns_pad(&mut app, false);
        for _ in 0..3 {
            pad_frame(&mut app, 16, &[], &[]);
            let f = &input_game(&app).frame;
            assert!(f.held.is_empty() && !f.modifiers.lb);
        }
    }

    #[test]
    fn a_tap_of_start_opens_the_menu_and_a_hold_the_window_ring() {
        let start = [GamepadButton::Start];
        let mut g = with_keys(game(BLADE), input::Profile::keyboard_action());
        let button = input::Source::Pad(input::PadButton::Start);
        let pad = &mut g.mapper.profiles[input::options::PAD];
        pad.rebind(Action::WindowRing, button, input::Modifiers::NONE);
        g.flash_hud = true;
        g.escape = false;
        let mut app = input_app(g);
        pad_frame(&mut app, 16, &start, &[]);
        assert!(!input_game(&app).escape);
        pad_frame(&mut app, 100, &[], &start);
        assert!(input_game(&app).escape);
        app.world_mut().resource_mut::<Game>().escape = false;

        pad_frame(&mut app, 16, &start, &[]);
        pad_frame(&mut app, 200, &[], &[]);
        assert!(input_game(&app).frame.pressed.is_empty());
        pad_frame(&mut app, 200, &[], &[]);
        assert_eq!(input_game(&app).frame.pressed, [Action::WindowRing]);
        pad_frame(&mut app, 200, &[], &[]);
        pad_frame(&mut app, 16, &[], &start);
        assert!(input_game(&app).frame.pressed.is_empty() && !input_game(&app).escape);

        // The older options screen closes on the press, and the release does
        // not open the menu again.
        app.world_mut().resource_mut::<Game>().menu.open = true;
        pad_frame(&mut app, 16, &start, &[]);
        assert!(!input_game(&app).menu.open);
        pad_frame(&mut app, 100, &[], &start);
        pad_frame(&mut app, 100, &[], &[]);
        assert!(!input_game(&app).menu.open && !input_game(&app).escape);
    }

    #[test]
    fn a_menu_above_preferences_keeps_start_to_itself() {
        let mut g = with_keys(game(GUN), input::Profile::keyboard_action());
        g.flash_prefs_open = true;
        g.escape = false;
        let mut app = input_app(g);
        menu_owns_pad(&mut app, true);
        pad_frame(&mut app, 16, &[GamepadButton::Start], &[]);
        assert!(!input_game(&app).escape, "menu_focus closes the window");
    }

    /// One frame of input, `ms` after the last, in which `keys` go down.
    fn input_frame(app: &mut App, ms: u64, keys: &[KeyCode]) {
        use bevy::ecs::system::RunSystemOnce;
        let passed = std::time::Duration::from_millis(ms);
        let world = app.world_mut();
        world.resource_mut::<Time>().advance_by(passed);
        world.resource_mut::<Time<Real>>().advance_by(passed);
        let mut input = world.resource_mut::<ButtonInput<KeyCode>>();
        input.release_all();
        input.clear();
        for key in keys {
            input.press(*key);
        }
        world.run_system_once(read_input).unwrap();
    }

    fn rolls(app: &mut App) -> Vec<(f32, f32)> {
        std::mem::take(&mut app.world_mut().resource_mut::<Game>().queued)
            .into_iter()
            .filter_map(|i| match i {
                Intent::Dodge { x, y } => Some((x, y)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn escape_and_start_close_preferences_on_character_select_too() {
        let asks = |charselect_active, typing, open, start| {
            let mut g = with_keys(game(GUN), input::Profile::keyboard_action());
            g.flash_prefs_open = open;
            let mut app = input_app(g);
            app.insert_resource(openhero_state::FlashInputState {
                typing,
                charselect_active,
            });
            if start {
                let mut pad = Gamepad::default();
                pad.digital_mut().press(GamepadButton::Start);
                app.world_mut().spawn(pad);
                input_frame(&mut app, 16, &[]);
            } else {
                input_frame(&mut app, 16, &[KeyCode::Escape]);
            }
            app.world().resource::<Game>().escape
        };
        for start in [false, true] {
            for charselect_active in [false, true] {
                assert!(asks(charselect_active, false, true, start));
                // A key or a button is being bound.
                assert!(!asks(charselect_active, true, true, start));
            }
            assert!(!asks(true, false, false, start), "nothing is open");
        }
    }

    #[test]
    fn the_classic_camera_is_in_the_middle_behind_an_open_window() {
        // The style is changed in the Preferences window, which stays open.
        // Autoplay steers the player itself, and must not hold the camera.
        let states: [fn(&mut Game); 5] = [
            |_| {},
            |g| g.flash_prefs_open = true,
            |g| g.menu.open = true,
            |g| g.creating = true,
            |g| g.menu.gameplay.autoplay = true,
        ];
        for (n, state) in states.into_iter().enumerate() {
            let mut app = input_app(game(GUN));
            let side = |app: &App| {
                let rig = app.world().resource::<Game>().rig;
                camera_view(&rig, Vec3::ZERO, &Default::default()).0.x
            };
            for _ in 0..120 {
                input_frame(&mut app, 16, &[]);
            }
            assert!(side(&app) > 0.5, "over the shoulder");
            let mut game = app.world_mut().resource_mut::<Game>();
            let g = &mut *game;
            state(g);
            // What a change to the Classic style does to the camera.
            g.style = CombatStyle::Classic;
            reset_action_camera(g);
            g.rig.toggle();
            for _ in 0..120 {
                input_frame(&mut app, 16, &[]);
            }
            assert!(side(&app).abs() < 1e-4, "state {n}: {}", side(&app));
        }
    }

    #[test]
    fn the_camera_key_drops_what_only_the_action_camera_shows() {
        let mut g = game(GUN);
        g.action_camera_shake = 1.5;
        g.action_fov_kick.offset_deg = 4.0;
        g.action_soft_aim_yaw = Some(1.0);
        g.free_shot = Some(FreeShot {
            point: Vec3::ONE,
            surface: false,
        });
        act(&mut g, &down(Action::ToggleActionCamera));
        assert_eq!(g.rig.mode, Mode::Classic);
        assert_eq!(
            (g.action_camera_shake, g.action_fov_kick.offset_deg),
            (0.0, 0.0)
        );
        assert!(g.action_soft_aim_yaw.is_none() && g.free_shot.is_none());
    }

    #[test]
    fn two_quick_taps_roll_the_way_the_camera_sees_the_key() {
        use KeyCode::{KeyA, KeyD, KeyW};
        let mut app = input_app(with_keys(game(BLADE), input::Profile::keyboard_action()));
        input_frame(&mut app, 1_000, &[KeyW]);
        input_frame(&mut app, 100, &[]);
        input_frame(&mut app, 100, &[KeyW]);
        assert_eq!(rolls(&mut app), [(0.0, 1.0)]);
        // The next tap starts over.
        input_frame(&mut app, 100, &[KeyW]);
        assert!(rolls(&mut app).is_empty());
        // Another key in between does too.
        input_frame(&mut app, 1_000, &[KeyA]);
        input_frame(&mut app, 50, &[KeyD]);
        input_frame(&mut app, 50, &[KeyA]);
        assert!(rolls(&mut app).is_empty());
        // The camera looks along +x here, so right is -y.
        app.world_mut().resource_mut::<Game>().rig.yaw = std::f32::consts::FRAC_PI_2;
        input_frame(&mut app, 1_000, &[KeyD]);
        input_frame(&mut app, 100, &[KeyD]);
        let rolled = rolls(&mut app);
        assert_eq!(rolled.len(), 1);
        assert!(rolled[0].0.abs() < 1e-4 && (rolled[0].1 + 1.0).abs() < 1e-4);
    }

    #[test]
    fn rebound_keys_turn_and_strafe_the_character() {
        use KeyCode::{KeyA, KeyJ, KeyK, KeyQ};
        let none = Modifiers::default();
        let mut keys = input::Profile::keyboard_mouse();
        keys.rebind(Action::TurnLeft, Source::Key("KeyJ".into()), none);
        keys.rebind(Action::StrafeRight, Source::Key("KeyK".into()), none);
        let mut g = with_keys(game(BLADE), keys);
        g.style = CombatStyle::Classic;
        g.rig.mode = Mode::Classic;
        g.facing = 0.0;
        let mut app = input_app(g);
        let steers = |app: &mut App, keys: &[KeyCode]| {
            input_frame(app, 100, keys);
            let g = app.world().resource::<Game>();
            (g.steer_keys.turn, g.steer_keys.strafe)
        };
        assert_eq!(steers(&mut app, &[KeyJ]), (-1.0, 0.0));
        let g = app.world().resource::<Game>();
        assert!(g.facing != 0.0 && g.movement == (0.0, 0.0));
        assert_eq!(steers(&mut app, &[KeyK]), (0.0, 1.0));
        assert!(app.world().resource::<Game>().movement != (0.0, 0.0));
        assert_eq!(steers(&mut app, &[KeyQ, KeyJ]), (-1.0, -1.0));
        // The old key does nothing any more.
        assert_eq!(steers(&mut app, &[KeyA]), (0.0, 0.0));
        assert_eq!(app.world().resource::<Game>().movement, (0.0, 0.0));

        // The action camera moves sideways with the turn keys as well.
        let mut g = app.world_mut().resource_mut::<Game>();
        g.style = CombatStyle::Action;
        g.rig.mode = Mode::Action;
        g.rig.yaw = 0.0;
        input_frame(&mut app, 100, &[KeyJ]);
        let left = app.world().resource::<Game>().movement;
        input_frame(&mut app, 100, &[KeyK]);
        let right = app.world().resource::<Game>().movement;
        assert!((left.0 + 1.0).abs() < 1e-4 && (right.0 - 1.0).abs() < 1e-4);
    }

    #[test]
    fn the_sticks_tilt_sets_the_speed_without_the_walk_toggle() {
        let mut g = with_keys(game(BLADE), input::Profile::keyboard_action());
        g.menu.gameplay.autoplay = false;
        g.walking = false;
        // One frame with the stick forward: its pace, and how far the player
        // asks to go.
        let push = |g: &mut Game, raw: f32| {
            g.mapper.axis(PadAxis::LeftY, raw);
            let f = g.mapper.finish(0.016);
            steer(g, &f, 0.016);
            let pace = stick_pace(g, &f);
            assert!(!g.walking, "the toggle stays off");
            (pace, g.movement.0.hypot(g.movement.1))
        };
        for mode in [Mode::Action, Mode::Classic] {
            g.rig.mode = mode;
            let mut last = -1.0;
            for raw in [0.35, 0.6, 1.0] {
                let (pace, length) = push(&mut g, raw);
                let pace = pace.unwrap();
                assert!(pace > last, "{raw}");
                assert!((length - 1.0).abs() < 1e-4, "{length}");
                last = pace;
            }
            assert_eq!(last, 1.0);
        }
        // A held combat sprint goes before a small tilt.
        push(&mut g, 0.0);
        me(&mut g).action_sprinting = true;
        assert_eq!(push(&mut g, 0.35).0, None);
        me(&mut g).action_sprinting = false;

        // How far `steps` steps in a direction go, in centimetres.
        let go = |g: &Game, pace: f32, (x, y): (f32, f32), steps: usize| {
            let mut rest = [0.0; 2];
            let mut at = [0.0f32; 2];
            for _ in 0..steps {
                let mut intents = [
                    (PLAYER, Intent::Move { x, y }),
                    (FOE, Intent::Move { x: 0.0, y: 1.0 }),
                ];
                walk_by_stick(&g.world, &mut intents, pace, &mut rest);
                let [(_, mine), (_, theirs)] = intents;
                assert!(matches!(theirs, Intent::Move { x: 0.0, y: 1.0 }));
                let Intent::Move { x, y } = mine else {
                    unreachable!()
                };
                let full = g.world.speed_of(PLAYER) as f32;
                // The sim rounds to whole centimetres.
                for (at, share) in at.iter_mut().zip([x, y]) {
                    let step = share * full;
                    assert!((step - step.round()).abs() < 1e-3);
                    *at += step.round();
                }
            }
            at
        };
        for (speed, pace, a_step) in [
            (sim::BASE_RUN_SPEED, 0.0, 5.6),
            (sim::BASE_RUN_SPEED, 0.5, 10.3),
            (sim::BASE_RUN_SPEED, 1.0, 15.0),
            (sim::SPRINT_SPEED, 0.0, 5.6),
            (sim::SPRINT_SPEED, 1.0, 20.0),
            (sim::WALK_SPEED, 1.0, 8.0),
        ] {
            me(&mut g).speed = speed;
            let way = 5f32.to_radians();
            let [x, y] = go(&g, pace, way.sin_cos(), 100);
            // Also a slow walk keeps its speed and its direction.
            assert!((x.hypot(y) - a_step * 100.0).abs() < 1.5, "{speed} {pace}");
            assert!((x.atan2(y) - way).abs() < 0.003, "{speed} {pace}");
        }
    }

    #[test]
    fn first_person_has_a_key_and_the_character_faces_where_the_player_looks() {
        use play::camera::{FOV_Y, FOV_Y_MAX};
        let mut g = with_keys(game(BLADE), input::Profile::keyboard_mouse());
        assert!(!g.menu.gameplay.first_person);
        act(&mut g, &down(Action::FirstPerson));
        assert!(g.menu.gameplay.first_person);
        act(&mut g, &down(Action::FirstPerson));
        assert!(!g.menu.gameplay.first_person);

        // In the classic camera W goes where the character faces. In first
        // person that is where the camera looks.
        g.menu.gameplay.autoplay = false;
        g.rig.mode = Mode::Classic;
        (g.facing, g.rig.yaw) = (0.0, 1.0);
        g.steer_keys.forward = 1.0;
        let f = g.mapper.finish(0.016);
        steer(&mut g, &f, 0.016);
        assert!(g.facing.abs() < 1e-4);
        g.rig.yaw = 1.0;
        g.rig.go_into_head(true, 1.0);
        steer(&mut g, &f, 0.016);
        assert!((g.facing - 1.0).abs() < 1e-4);
        assert!((g.movement.0 - 1f32.sin()).abs() < 1e-4);

        // The field of view goes over to the chosen one, and what a dodge adds
        // to it stays.
        g.menu.gameplay.first_person_fov = 90.0;
        assert!((first_person_fov(&g, 0.0, 1.6, 0.0) - FOV_Y).abs() < 1e-3);
        assert!((first_person_fov(&g, 0.0, 1.6, 1.0) - 64.01).abs() < 0.01);
        g.style = CombatStyle::Action;
        g.rig.mode = Mode::Action;
        let behind = viewer::tune::ActionMode::current().base_fov_degrees;
        assert!((first_person_fov(&g, behind + 5.0, 1.6, 1.0) - 69.01).abs() < 0.01);
        assert!((first_person_fov(&g, behind + 5.0, 1.6, 0.0) - behind - 5.0).abs() < 1e-3);
        g.menu.gameplay.first_person_fov = 110.0;
        assert_eq!(first_person_fov(&g, behind, 1.0, 1.0), FOV_Y_MAX);
    }

    #[test]
    fn a_heals_effects_go_to_who_it_heals() {
        const ALLY: EntityId = EntityId(901);
        const HEAL: AbilityId = AbilityId(9_010);
        const CHANNEL: AbilityId = AbilityId(9_011);
        const GROUND: AbilityId = AbilityId(9_012);
        let amount = sim::Heal {
            coefficient: 1.0,
            standard_health: 100.0,
            share: (0.05, 0.05),
        };
        let mut g = game(BLADE);
        let at = me(&mut g).position;
        let ally = sim::Unit::new(ALLY, 1_000_000, [at[0] + 300, at[1], at[2]], false);
        g.world.units.push(ally);
        let instant = sim::AbilityDef::healing(HEAL, amount, 3_000);
        let mut channel = sim::AbilityDef::healing(CHANNEL, amount, 3_000);
        channel.activation = Some(swtor_prep::combat::Activation::channel(3_000, 1_000, false));
        let mut ground = sim::AbilityDef::healing(GROUND, amount, 3_000);
        ground.target_rule = sim::TargetRule::GroundAoE;
        ground.aoe = sim::AoE::GroundCircle {
            radius_cm: 500,
            max_targets: 8,
        };
        g.world.abilities.extend([instant, channel, ground]);
        let used = |g: &mut Game, ability: AbilityId, aim: Aim| {
            let u = me(g);
            u.caster.activating = None;
            u.gcd_until = 0;
            g.world.step(&[(PLAYER, Intent::Use { ability, aim })]);
            let events = &g.world.events;
            let at = events
                .iter()
                .position(|e| matches!(e, Event::Used { by: PLAYER, .. }))
                .unwrap_or_else(|| panic!("{ability:?} was not used: {events:?}"));
            heal_used_on(&g.world, at, Some(aim))
        };
        for (target, to) in [(Some(FOE), PLAYER), (None, PLAYER), (Some(ALLY), ALLY)] {
            me(&mut g).target = target;
            for ability in [HEAL, CHANNEL] {
                for aim in [Aim::None, target.map_or(Aim::None, Aim::Target)] {
                    let on = used(&mut g, ability, aim);
                    assert_eq!(on, Some((Some(to), None)), "{ability:?} at {target:?}");
                    // The character turns to a friend, never to an enemy.
                    let faced = faced_by(&g, ability, target.map_or(Aim::None, Aim::Target));
                    assert_eq!(faced, Some(to).filter(|t| *t != PLAYER));
                }
            }
        }
        // A heal put on the ground keeps its place.
        let place = at.map(|v| v as f32 / 100.0);
        let on = used(&mut g, GROUND, Aim::Ground(place));
        assert_eq!(on, Some((None, Some(at))));
        // An attack is no heal.
        me(&mut g).target = Some(FOE);
        me(&mut g).facing_deg = 0;
        assert_eq!(used(&mut g, GUN, Aim::Target(FOE)), None);
    }

    #[test]
    fn a_double_tap_counts_real_time_and_needs_its_rule_and_option() {
        use KeyCode::KeyW;
        // The sim's clock stands still through this whole test.
        let mut app = input_app(game(BLADE));
        input_frame(&mut app, 1_000, &[KeyW]);
        input_frame(&mut app, 400, &[KeyW]);
        assert!(rolls(&mut app).is_empty(), "too slow");
        let off: [fn(&mut Game); 4] = [
            |g| g.world.rules.dodge = false,
            |g| g.menu.gameplay.action_double_tap_dodge = false,
            |g| g.flash_prefs_open = true,
            |g| {
                g.style = CombatStyle::Classic;
                g.rig.toggle();
            },
        ];
        for (n, off) in off.into_iter().enumerate() {
            let mut g = game(BLADE);
            g.menu.gameplay.action_double_tap_dodge = true;
            off(&mut g);
            let mut app = input_app(g);
            input_frame(&mut app, 1_000, &[KeyW]);
            input_frame(&mut app, 100, &[KeyW]);
            assert!(rolls(&mut app).is_empty(), "case {n}");
        }
    }

    fn foe(g: &mut Game) -> &mut sim::Unit {
        g.world.units.iter_mut().find(|u| u.id == FOE).unwrap()
    }

    fn goes_ahead(g: &Game, ability: AbilityId) -> bool {
        matches!(aim_for(g, ability), Aim::Facing(_))
    }

    #[test]
    fn an_attack_goes_to_a_target_it_can_strike_and_else_along_the_crosshair() {
        let mut g = game(GUN);
        assert!(goes_ahead(&g, GUN), "no target");
        g.soft.lock_on(FOE);
        assert_eq!(aim_for(&g, GUN), Aim::Target(FOE));
        // 6 m is too far for the blade, which reaches 4 m past the larger body.
        assert!(goes_ahead(&g, BLADE));
        let at = me(&mut g).position;
        foe(&mut g).position = [at[0], at[1] + 3_100, at[2]];
        assert_eq!(aim_for(&g, GUN), Aim::Target(FOE), "its edge is in reach");
        foe(&mut g).position = [at[0], at[1] + 3_600, at[2]];
        assert!(goes_ahead(&g, GUN), "out of reach");
        // A rancor's body reaches 7 m from its centre.
        foe(&mut g).body_radius = 700;
        assert_eq!(aim_for(&g, GUN), Aim::Target(FOE));
        foe(&mut g).body_radius = sim::DEFAULT_BODY_RADIUS_CM;
        foe(&mut g).position = [at[0], at[1] + 500, at[2]];
        let gun = |d: &sim::AbilityDef| d.id == GUN;
        let i = g.world.abilities.iter().position(gun).unwrap();
        g.world.abilities[i].min_range = 1_000;
        assert!(goes_ahead(&g, GUN), "too close");
        g.world.abilities[i].min_range = 0;
        g.world.sight = Some(sim::SightHook::new(|_: [i32; 3], _: [i32; 3]| true));
        g.world.abilities[i].flags.requires_line_of_sight = false;
        assert_eq!(aim_for(&g, GUN), Aim::Target(FOE));
        assert!(matches!(swing_aim(&g, GUN), Aim::Facing(_)));
        g.world.abilities[i].flags.requires_line_of_sight = true;
        assert!(goes_ahead(&g, GUN), "out of sight");
        g.world.sight = None;
        foe(&mut g).hp = 0;
        assert!(goes_ahead(&g, GUN), "dead");
    }

    #[test]
    fn a_large_body_is_a_target_from_farther_away() {
        let mut g = game(GUN);
        let at = me(&mut g).position;
        foe(&mut g).position = [at[0], at[1] + 4_500, at[2]];
        let near = |g: &Game| {
            candidates_within(&g.world, TARGET_REACH_CM)
                .iter()
                .any(|c| c.id == FOE)
        };
        assert!(!near(&g));
        foe(&mut g).body_radius = 700;
        assert!(near(&g));
    }

    #[test]
    fn each_blow_of_a_guns_burst_waits_for_its_own_bolt() {
        let g = game(GUN);
        let shooter = EntityId(99_101);
        driven::set_body_weapon(shooter, swtor_world::clipset::Weapon::Rifle);
        let hit = |ability: AbilityId| Event::Hit {
            by: shooter,
            on: FOE,
            ability,
            amount: 5,
            critical: false,
            shielded: false,
            absorbed: 0,
            periodic: false,
        };
        let rolled = Event::Avoided {
            by: shooter,
            on: FOE,
            ability: GUN,
            why: sim::Avoided::Dodge,
        };
        let events = [hit(BLADE), hit(GUN), rolled, hit(GUN)];
        let blows = viewer_bodies::held_hits::number_blows(&events, |a| ranged_attack(&g.world, a));
        let places: Vec<Option<(u16, u16)>> =
            blows.iter().map(|b| b.map(|b| (b.index, b.of))).collect();
        assert_eq!(places, [None, Some((0, 3)), Some((1, 3)), Some((2, 3))]);
        assert_eq!(bolts_drawn(&events, &blows), [GUN]);
        let (now, held) = viewer_bodies::held_hits::split_events(&events, &blows, |a| a == GUN);
        assert_eq!(now, [hit(BLADE)]);
        assert_eq!(held.len(), 3);
        // A body without a gun draws no bolt, so its blows wait for none.
        driven::set_body_weapon(shooter, swtor_world::clipset::Weapon::Saber);
        assert!(bolts_drawn(&events, &blows).is_empty());
    }

    #[test]
    fn a_target_is_visible_when_the_line_between_the_eyes_is_clear() {
        let mut g = game(GUN);
        // A wall that is 1.7 m high. The sight line of two standing bodies
        // runs 1.8 m above the ground.
        let floor = me(&mut g).position[2];
        g.world.sight = Some(sim::SightHook::new(move |a: [i32; 3], b: [i32; 3]| {
            a[2].min(b[2]) < floor + 170
        }));
        let seen = |g: &Game| {
            candidates(&g.world)
                .iter()
                .any(|c| c.id == FOE && c.visible)
        };
        assert!(seen(&g));
        // Both points of an enemy in crouched cover are lower than the wall.
        foe(&mut g).in_cover = true;
        assert!(!seen(&g));
    }

    #[test]
    fn a_locked_target_out_of_reach_keeps_leaps_and_the_plain_rules() {
        let mut g = game(BLADE);
        g.soft.lock_on(FOE);
        let blade = |d: &sim::AbilityDef| d.id == BLADE;
        let i = g.world.abilities.iter().position(blade).unwrap();
        for (leap, pull, damage) in [(true, false, 100), (false, true, 100), (false, false, 0)] {
            let def = &mut g.world.abilities[i];
            (def.leap, def.pull, def.damage) = (leap, pull, damage);
            assert_eq!(aim_for(&g, BLADE), Aim::Target(FOE));
        }
        let def = &mut g.world.abilities[i];
        (def.leap, def.pull, def.damage) = (false, false, 100);
        assert!(goes_ahead(&g, BLADE));
        g.world.rules.free_aim = false;
        assert_eq!(aim_for(&g, BLADE), Aim::Target(FOE));
        g.rig.mode = Mode::Classic;
        assert_eq!(aim_for(&g, BLADE), Aim::None);
    }

    #[test]
    fn every_way_to_attack_works_with_nothing_targeted() {
        let ahead = |i: &Intent| {
            matches!(
                i,
                Intent::Use {
                    ability: GUN,
                    aim: Aim::Facing(_)
                }
            )
        };
        let mut g = game(GUN);
        g.action_soft_aim_yaw = Some(2.0);
        press(&mut g, Press::Ability(GUN));
        assert!(g.queued.iter().any(ahead));
        assert!(g.action_soft_aim_yaw.is_none() && g.action_weapon_drawn);

        // The held attack asks this each tick.
        assert!(g.world.check_aim(PLAYER, GUN, aim_for(&g, GUN)).is_ok());

        // The one-button rotation, and what the quickbar shows.
        g.rotation = play::rotation::Priority {
            discipline: String::new(),
            rules: vec![play::rotation::Rule {
                ability: GUN,
                when: vec![
                    play::rotation::Condition::Ready,
                    play::rotation::Condition::InRange,
                ],
            }],
        };
        assert_eq!(check_press(&g, GUN), Ok(()));
        assert_eq!(next_in_rotation(&g), Some(GUN));
        g.queued.clear();
        press(&mut g, Press::Rotation);
        assert!(g.queued.iter().any(ahead));
        // A target out of reach does not stop it either.
        foe(&mut g).position[1] += 9_000;
        me(&mut g).target = Some(FOE);
        assert_eq!(next_in_rotation(&g), Some(GUN));
        g.world.rules.free_aim = false;
        assert_ne!(check_press(&g, GUN), Ok(()));

        // A light attack.
        let mut g = game(GUN);
        asks(&mut g, &down(Action::Attack));
        let up = frame(&[], &[Action::Attack], &[]);
        assert!(matches!(
            asks(&mut g, &up)[..],
            [Intent::LightAttack {
                ability: GUN,
                aim: Aim::Facing(_)
            }]
        ));
    }

    #[test]
    fn a_shot_without_a_target_ends_where_the_crosshair_points() {
        use fmt_swtor::math::V3;
        use viewer::collision::{Collision, Triangle};
        let mut g = game(GUN);
        me(&mut g).position = [0, 0, 0];
        g.rig.distance = 6.0;
        g.rig.shoulder = 0.55;
        // The practice arena has a floor and no collision.
        let mut walk = Walk::default();
        let down = shot_point(&g, &walk, [0.0, 0.8, -0.6], 30.0);
        assert!(down.surface && down.point.y.abs() < 1e-3, "{down:?}");
        assert!((down.point.x - 0.55).abs() < 1e-3 && down.point.z < 0.0);
        let sky = shot_point(&g, &walk, [0.0, 0.6, 0.8], 30.0);
        assert!(!sky.surface && sky.point.y > 20.0, "{sky:?}");
        assert!((sky.point.length() - 30.0).abs() < 1e-2);

        // Walls 10 m ahead and 1.5 m behind, where the camera would be.
        let wall = |z: f32| {
            let (low, high, side) = (-1.0, 40.0, 40.0);
            [
                Triangle::new(
                    V3::new(-side, low, z),
                    V3::new(side, low, z),
                    V3::new(side, high, z),
                ),
                Triangle::new(
                    V3::new(-side, low, z),
                    V3::new(side, high, z),
                    V3::new(-side, high, z),
                ),
            ]
        };
        walk.collision =
            std::sync::Arc::new(Collision::from_triangles([wall(-10.0), wall(1.5)].concat()));
        let hit = shot_point(&g, &walk, [0.0, 1.0, 0.0], 30.0);
        assert!(hit.surface && (hit.point.z + 10.0).abs() < 1e-2, "{hit:?}");
        // The wall is past a blade's reach.
        let short = shot_point(&g, &walk, [0.0, 1.0, 0.0], 4.0);
        assert!(!short.surface && short.point.z > -4.01, "{short:?}");
        // Something between the camera and the character is passed over.
        walk.collision =
            std::sync::Arc::new(Collision::from_triangles([wall(-10.0), wall(0.2)].concat()));
        let hit = shot_point(&g, &walk, [0.0, 1.0, 0.0], 30.0);
        assert!((hit.point.z + 10.0).abs() < 1e-2, "{hit:?}");
    }

    #[test]
    fn the_place_of_a_shot_is_set_with_the_attack_and_goes_with_a_target() {
        let mut g = game(GUN);
        let walk = Walk::default();
        foe(&mut g).position[1] -= 9_000;
        me(&mut g).target = Some(FOE);
        press(&mut g, Press::Ability(GUN));
        let intents: Vec<_> = g.queued.drain(..).map(|i| (PLAYER, i)).collect();
        g.world.step(&intents);
        follow_free_shot(&mut g, &walk);
        assert!(g.free_shot.is_some_and(|s| !s.surface));
        assert_eq!(struck_along(&g.world, GUN, Some(FOE)), None);
        // The place stays while the character turns and nothing new is fired.
        let first = g.free_shot;
        g.rig.yaw = 1.0;
        g.world.step(&[]);
        follow_free_shot(&mut g, &walk);
        assert_eq!(g.free_shot, first);

        let at = me(&mut g).position;
        foe(&mut g).position = [at[0], at[1] + 500, at[2]];
        me(&mut g).gcd_until = 0;
        let aim = Aim::Target(FOE);
        g.world.step(&[(PLAYER, Intent::Use { ability: GUN, aim })]);
        follow_free_shot(&mut g, &walk);
        assert!(g.free_shot.is_none());
    }

    /// What lies under the crosshair, with nothing drawn.
    fn crosshair(g: &Game, walk: &Walk) -> Option<viewer::state::Crosshair> {
        use bevy::ecs::system::SystemState;
        let mut world = bevy::prelude::World::new();
        let mut state: SystemState<(AimedBodies, Query<&GlobalTransform>)> =
            SystemState::new(&mut world);
        let (bodies, joints) = state.get_mut(&mut world).unwrap();
        under_crosshair(g, walk, &bodies, &joints)
    }

    #[test]
    fn the_crosshair_finds_the_nearest_of_a_wall_and_a_body() {
        use fmt_swtor::math::V3;
        use viewer::collision::{Collision, Triangle};
        let mut g = game(GUN);
        me(&mut g).position = [0, 0, 0];
        foe(&mut g).position = [0, 600, 0];
        g.rig.shoulder = 0.0;
        let mut walk = Walk::default();
        let seen = crosshair(&g, &walk).unwrap();
        assert_eq!((seen.body, seen.surface), (Some(FOE), false));
        assert!((-6.5..-5.5).contains(&seen.point.z), "{seen:?}");

        let wall = |z: f32| {
            let (low, high, side) = (-1.0, 40.0, 40.0);
            let p = |x, y| V3::new(x, y, z);
            Collision::from_triangles([
                Triangle::new(p(-side, low), p(side, low), p(side, high)),
                Triangle::new(p(-side, low), p(side, high), p(-side, high)),
            ])
        };
        walk.collision = std::sync::Arc::new(wall(-10.0));
        assert_eq!(crosshair(&g, &walk).unwrap().body, Some(FOE));
        walk.collision = std::sync::Arc::new(wall(-3.0));
        let seen = crosshair(&g, &walk).unwrap();
        assert_eq!((seen.body, seen.surface), (None, true));
        assert!((seen.point.z + 3.0).abs() < 1e-2, "{seen:?}");

        // A dead body and an enemy who hides are passed over.
        walk.collision = std::sync::Arc::new(wall(-10.0));
        foe(&mut g).stealthed = true;
        assert_eq!(crosshair(&g, &walk).unwrap().body, None);
        foe(&mut g).stealthed = false;
        foe(&mut g).hp = 0;
        let seen = crosshair(&g, &walk).unwrap();
        assert_eq!((seen.body, seen.surface), (None, true));
        assert!((seen.point.z + 10.0).abs() < 1e-2, "{seen:?}");
    }

    #[test]
    fn only_the_action_style_in_its_camera_has_a_crosshair() {
        let mut g = game(GUN);
        let walk = Walk::default();
        assert!(crosshair(&g, &walk).is_some());
        for style in [CombatStyle::Classic, CombatStyle::Tactical] {
            g.style = style;
            assert_eq!(crosshair(&g, &walk), None);
        }
        g.style = CombatStyle::Action;
        g.rig.mode = Mode::Classic;
        assert_eq!(crosshair(&g, &walk), None);
    }

    #[test]
    fn a_ray_meets_a_thick_line_where_it_enters_it() {
        let line = (Vec3::new(5.0, -1.0, 0.0), Vec3::new(5.0, 1.0, 0.0));
        let meets = |from, length| ray_meets(from, Vec3::X, length, line, 0.5);
        assert!((meets(Vec3::ZERO, 10.0).unwrap() - 4.5).abs() < 1e-3);
        assert_eq!(meets(Vec3::Z * 0.6, 10.0), None);
        assert_eq!(meets(Vec3::Y * 1.6, 10.0), None);
        assert_eq!(meets(Vec3::ZERO, 4.0), None);
        assert_eq!(meets(Vec3::X * 6.0, 10.0), None);
        // A joint without a parent is a ball.
        let ball = (Vec3::X * 5.0, Vec3::X * 5.0);
        let at = ray_meets(Vec3::ZERO, Vec3::X, 10.0, ball, 0.5).unwrap();
        assert!((at - 4.5).abs() < 1e-3);
    }
}

/// What the Interact key uses, without a window.
#[cfg(test)]
mod interact_target_tests {
    use super::*;
    use play::interact::{
        CursorAction, CursorState, DEFAULT_INTERACT_REACH_M, HoverResult, Interactable,
        InteractableKind,
    };

    const BODY: EntityId = EntityId(900);

    /// A game with nobody and nothing near the player, who stands at the
    /// origin.
    fn game(mode: Mode) -> Game {
        let mut g = crate::new_game(false);
        g.world.units.retain(|u| u.id == PLAYER);
        g.world.units[0].position = [0; 3];
        g.npcs.clear();
        g.interactables.clear();
        g.picked_npc = None;
        g.hover = None;
        g.rig.mode = mode;
        g.rig.cursor_free = false;
        g
    }

    /// An NPC `x` centimetres away who talks.
    fn talker(g: &mut Game, record: &str, x: i32) -> usize {
        g.npcs.push(Npc {
            name: record.into(),
            record: record.into(),
            position: [x, 0, 0],
            conversation: Some("cnv.a".into()),
            screen_name: None,
            phased_out: false,
            vendor_packages: vec![],
            vendor_repair: false,
            encounter: None,
            stands: None,
        });
        g.npcs.len() - 1
    }

    /// A terminal `x` metres away.
    fn terminal(g: &mut Game, id: u64, x: f32) -> usize {
        g.interactables.push(Interactable {
            id,
            name: format!("Terminal {id}"),
            record: format!("plc.test.terminal_{id}"),
            kind: InteractableKind::Terminal,
            position: [x, 0.0, 0.0],
            bounds: None,
            reach_m: DEFAULT_INTERACT_REACH_M,
            channel_ms: 0,
            restricted: false,
            phased_out: false,
            closed: false,
            collider_index: None,
            destroys: false,
            use_ability: None,
        });
        g.interactables.len() - 1
    }

    /// A dead enemy `x` centimetres away, with loot.
    fn corpse(g: &mut Game, x: i32) {
        let mut u = sim::Unit::new(BODY, 100, [x, 0, 0], true);
        u.hp = 0;
        g.world.units.push(u);
        g.corpse_loot.insert(BODY, None);
    }

    /// The pointer's answer for something `distance_m` away.
    fn over(g: &mut Game, id: u64, distance_m: f32) {
        g.hover = Some(HoverResult {
            id,
            action: CursorAction::Interact,
            state: CursorState::Valid,
            distance_m,
        });
    }

    /// Rules that turn the player away from the object `id`.
    fn refusing(id: u64) -> openhero_state::phases::PhasedPlaceables {
        let mut meta = swtor_story::placeables::PlaceableMeta::default();
        meta.rules.required_level = Some(1_000);
        let mut placeables = openhero_state::phases::PhasedPlaceables::default();
        placeables.push(openhero_state::phases::PhasedPlaceableEntry {
            record: format!("plc.test.terminal_{id}"),
            interactable_id: Some(id),
            root_entity: Entity::PLACEHOLDER,
            child_pieces: Default::default(),
            marker_entity: None,
            meta,
            collision_instances: vec![],
            blocks_walking: false,
            door_lock: Default::default(),
        });
        placeables
    }

    /// One run of the Interact action. `key` is whether the key was pressed,
    /// and not the mouse.
    fn interact_once(
        g: Game,
        placeables: Option<openhero_state::phases::PhasedPlaceables>,
        key: bool,
    ) -> App {
        use bevy::ecs::system::RunSystemOnce;
        let mut app = App::new();
        app.insert_resource(g)
            .init_resource::<QuestIndex>()
            .insert_resource(Walk::default());
        if let Some(placeables) = placeables {
            app.insert_resource(placeables);
        }
        let mut game = app.world_mut().resource_mut::<Game>();
        game.interact = true;
        game.frame = Frame::default();
        if key {
            game.frame.pressed.push(Action::Interact);
        }
        app.world_mut().run_system_once(interact).unwrap();
        app
    }

    #[test]
    fn the_pointer_is_on_the_nearest_one_in_sight() {
        let near_and_hidden = [(4.0, false), (2.0, false)];
        let in_sight = [(9.0, true), (7.0, true), (7.0, true), (30.0, true)];
        let all = [&in_sight[..1], &near_and_hidden, &in_sight[1..]].concat();
        let looks = std::cell::Cell::new(0);
        let below = (0..all.len()).map(|i| (all[i].0, Pick::Npc(i))).collect();
        let pick = nearest_in_sight(below, |along, pick| {
            looks.set(looks.get() + 1);
            let Pick::Npc(i) = *pick else {
                panic!("{pick:?} was not there")
            };
            assert_eq!(along, all[i].0);
            all[i].1
        });
        // The first one of the two at 7.
        assert_eq!(pick, Some(Pick::Npc(3)));
        // Nobody looked at the two that are farther away.
        assert_eq!(looks.get(), 3);
        assert_eq!(
            nearest_in_sight(vec![(1.0, Pick::Npc(0))], |_, _| false),
            None
        );
    }

    #[test]
    fn a_scene_that_fades_in_holds_the_key_back() {
        let mut g = game(Mode::Action);
        terminal(&mut g, 1, 1.0);
        assert!(interact_target(&g, None).is_some());
        g.begin_scene();
        assert_eq!(interact_target(&g, None), None);
    }

    #[test]
    fn mailboxes_and_taxi_pads_need_no_aim_in_the_action_camera() {
        for kind in [InteractableKind::Mailbox, InteractableKind::Taxi] {
            let mut g = game(Mode::Action);
            let n = terminal(&mut g, 1, 1.0);
            g.interactables[n].kind = kind;
            assert_eq!(
                interact_target(&g, None),
                Some(InteractTarget::Object(n)),
                "{kind:?}"
            );
            // In the classic camera a click uses them, as in SWTOR.
            g.rig.mode = Mode::Classic;
            assert_eq!(interact_target(&g, None), None, "{kind:?}");
        }
    }

    #[test]
    fn the_interact_key_also_takes_cover_when_the_option_is_on() {
        let orders = |g: Game| {
            let app = interact_once(g, None, true);
            let g = app.world().resource::<Game>();
            (g.queued.clone(), g.answer_call, g.used_object)
        };
        let at_cover = |on: bool| {
            let mut g = game(Mode::Action);
            g.style = crate::options::CombatStyle::Action;
            g.rig.cursor_free = false;
            g.menu.gameplay.action_interact_covers = on;
            g.world.units[0].can_take_cover = true;
            let at = g.world.units[0].position;
            g.world.cover_points = vec![sim::CoverPoint {
                position: at,
                facing_deg: 0,
                half_length_cm: 0,
                height_cm: 100,
            }];
            g.cover_mark = Some(0);
            g
        };
        let take = vec![Intent::Cover(CoverOrder::Take(0))];
        assert_eq!(orders(at_cover(true)), (take.clone(), false, None));
        // Off, the key does what it always did.
        assert_eq!(orders(at_cover(false)), (vec![], true, None));
        // With no fight and no cover in view, it answers a call.
        let mut g = at_cover(true);
        g.cover_mark = None;
        assert_eq!(orders(g), (vec![], true, None));
        // In cover it leaves.
        let mut g = at_cover(true);
        g.cover_mark = None;
        g.world.units[0].in_cover = true;
        assert_eq!(orders(g).0, [Intent::Cover(CoverOrder::Leave)]);

        // Something close by does not get in the way of the cover, but what
        // the crosshair is on does.
        let mut g = at_cover(true);
        let n = terminal(&mut g, 1, 1.0);
        assert_eq!(target_in_reach(&g, None, None, false), None);
        over(&mut g, 1, 1.0);
        let on = Some(Pick::Interactable(n));
        let object = Some(InteractTarget::Object(n));
        assert_eq!(target_in_reach(&g, None, on, false), object);
        // A mission object with nothing to use it by is a part of the cover.
        g.interactables[n].kind = InteractableKind::MissionObject;
        assert_eq!(target_in_reach(&g, None, on, false), None);
        g.menu.gameplay.action_interact_covers = false;
        assert_eq!(target_in_reach(&g, None, on, false), object);
    }

    #[test]
    fn a_decoration_is_never_what_interact_uses() {
        let mut g = game(Mode::Action);
        let n = terminal(&mut g, 1, 1.0);
        g.interactables[n].kind = InteractableKind::Decoration;
        assert_eq!(interact_target(&g, None), None);
        over(&mut g, 1, 1.0);
        let on = Some(Pick::Interactable(n));
        assert_eq!(target_in_reach(&g, None, on, false), None);
    }

    #[test]
    fn the_crosshair_wins_in_reach_and_loses_out_of_reach() {
        let mut g = game(Mode::Action);
        let near = talker(&mut g, "spn.near", 100);
        let far = talker(&mut g, "spn.far", 300);
        let on = Some(Pick::Npc(far));
        over(&mut g, far as u64, 3.0);
        assert_eq!(
            target_in_reach(&g, None, on, false),
            Some(InteractTarget::Npc(far))
        );
        over(&mut g, far as u64, 30.0);
        assert_eq!(
            target_in_reach(&g, None, on, false),
            Some(InteractTarget::Npc(near))
        );
        // A free cursor has no crosshair.
        over(&mut g, far as u64, 3.0);
        g.rig.cursor_free = true;
        assert_eq!(
            target_in_reach(&g, None, on, false),
            Some(InteractTarget::Npc(near))
        );
    }

    #[test]
    fn someone_with_nothing_to_say_under_the_crosshair_is_no_target() {
        let mut g = game(Mode::Action);
        let idle = talker(&mut g, "spn.idle", 100);
        g.npcs[idle].conversation = None;
        let object = terminal(&mut g, 1, 2.0);
        over(&mut g, idle as u64, 1.0);
        assert_eq!(
            target_in_reach(&g, None, Some(Pick::Npc(idle)), true),
            Some(InteractTarget::Object(object))
        );
    }

    #[test]
    fn the_action_camera_takes_the_closest_of_every_kind() {
        let mut g = game(Mode::Action);
        let object = terminal(&mut g, 1, 3.5);
        let closest = |g: &Game| target_in_reach(g, None, None, true);
        assert_eq!(closest(&g), Some(InteractTarget::Object(object)));
        let npc = talker(&mut g, "spn.guard", 300);
        assert_eq!(closest(&g), Some(InteractTarget::Npc(npc)));
        let droid = talker(&mut g, "spn.test.taxi.droid", 200);
        g.npcs[droid].conversation = None;
        assert_eq!(closest(&g), Some(InteractTarget::Npc(droid)));
        // Without a taxi window the droid is of no use.
        assert_eq!(
            target_in_reach(&g, None, None, false),
            Some(InteractTarget::Npc(npc))
        );
        corpse(&mut g, 100);
        assert_eq!(closest(&g), Some(InteractTarget::Corpse(BODY)));
        // Once it is empty it is passed over.
        g.corpse_loot.insert(BODY, Some(0));
        assert_eq!(closest(&g), Some(InteractTarget::Npc(droid)));
        // The one the player clicked before does not go first here.
        g.picked_npc = Some(npc);
        assert_eq!(closest(&g), Some(InteractTarget::Npc(droid)));
    }

    #[test]
    fn the_classic_camera_keeps_its_order() {
        let mut g = game(Mode::Classic);
        let target = |g: &Game| target_in_reach(g, None, None, true);
        corpse(&mut g, 50);
        assert_eq!(target(&g), None, "corpses are clicked");
        let object = terminal(&mut g, 1, 0.5);
        assert_eq!(target(&g), Some(InteractTarget::Object(object)));
        let droid = talker(&mut g, "spn.test.taxi.droid", 100);
        g.npcs[droid].conversation = None;
        assert_eq!(target(&g), Some(InteractTarget::Npc(droid)));
        let near = talker(&mut g, "spn.near", 200);
        assert_eq!(target(&g), Some(InteractTarget::Npc(near)));
        let far = talker(&mut g, "spn.far", 300);
        assert_eq!(target(&g), Some(InteractTarget::Npc(near)));
        g.picked_npc = Some(far);
        assert_eq!(target(&g), Some(InteractTarget::Npc(far)));
        g.picked_npc = Some(droid);
        assert_eq!(target(&g), Some(InteractTarget::Npc(droid)));
        assert!(opens_taxi(&g, &g.npcs[droid], true));
        // The clicked one is out of reach.
        g.npcs[far].position = [5_000, 0, 0];
        g.picked_npc = Some(far);
        assert_eq!(target(&g), Some(InteractTarget::Npc(near)));
    }

    #[test]
    fn a_refusing_object_loses_to_a_usable_one() {
        let refusing = refusing(1);
        for mode in [Mode::Action, Mode::Classic] {
            let mut g = game(mode);
            let refuses = terminal(&mut g, 1, 1.0);
            assert_eq!(target_in_reach(&g, Some(&refusing), None, false), None);
            let usable = terminal(&mut g, 2, 3.0);
            over(&mut g, 1, 1.0);
            assert_eq!(
                target_in_reach(
                    &g,
                    Some(&refusing),
                    Some(Pick::Interactable(refuses)),
                    false
                ),
                Some(InteractTarget::Object(usable))
            );
        }
    }

    #[test]
    fn a_refusing_object_says_why_and_leaves_the_key_to_a_call() {
        let mut g = game(Mode::Classic);
        terminal(&mut g, 1, 1.0);
        g.log.clear();
        let app = interact_once(g, Some(refusing(1)), true);
        let g = app.world().resource::<Game>();
        assert_eq!(g.used_object, None);
        assert_eq!(g.log.len(), 1);
        assert!(g.answer_call);
    }

    #[test]
    fn nothing_is_the_target_while_something_covers_the_game() {
        let covers: [fn(&mut Game); 7] = [
            |g| g.menu.open = true,
            |g| g.flash_prefs_open = true,
            |g| g.flash_window_open = true,
            |g| g.creating = true,
            |g| g.ability_wheel.open = true,
            |g| g.world.units[0].hp = 0,
            |g| g.world.units.clear(),
        ];
        let mut g = game(Mode::Classic);
        let npc = talker(&mut g, "spn.near", 100);
        assert_eq!(interact_target(&g, None), Some(InteractTarget::Npc(npc)));
        for cover in covers {
            let mut g = game(Mode::Classic);
            talker(&mut g, "spn.near", 100);
            cover(&mut g);
            assert_eq!(interact_target(&g, None), None);
        }
    }

    #[test]
    fn only_the_pads_own_menu_button_closes_preferences() {
        use input::{Modifiers, PadButton, Profile};
        for pad in [Profile::gamepad(), Profile::gamepad_action()] {
            let mut profiles = vec![Profile::keyboard_mouse(), pad];
            assert!(opens_menu(&profiles, PadButton::Start));
            assert!(!opens_menu(&profiles, PadButton::South));
            // A player can give the button to something else.
            profiles[1].bind(
                Source::Pad(PadButton::Start),
                Modifiers::NONE,
                Action::Interact,
            );
            assert!(!opens_menu(&profiles, PadButton::Start));
        }
    }

    #[test]
    fn the_target_is_written_for_the_marker() {
        use bevy::ecs::system::RunSystemOnce;
        let mut g = game(Mode::Classic);
        let npc = talker(&mut g, "spn.near", 100);
        let mut app = App::new();
        app.insert_resource(g);
        app.world_mut()
            .run_system_once(update_interact_target)
            .unwrap();
        assert_eq!(
            app.world().resource::<Game>().interact_target,
            Some(InteractTarget::Npc(npc))
        );
        app.insert_resource(openhero_state::FlashInputState {
            typing: false,
            charselect_active: true,
        });
        app.world_mut()
            .run_system_once(update_interact_target)
            .unwrap();
        assert_eq!(app.world().resource::<Game>().interact_target, None);
    }

    #[test]
    fn the_key_with_nothing_in_reach_asks_for_the_call() {
        for (style, mode) in [
            (CombatStyle::Classic, Mode::Classic),
            (CombatStyle::Tactical, Mode::Classic),
            (CombatStyle::Action, Mode::Classic),
            (CombatStyle::Action, Mode::Action),
        ] {
            let mut g = game(mode);
            g.style = style;
            let app = interact_once(g, None, true);
            assert!(app.world().resource::<Game>().answer_call);
        }
        // A click on somebody with nothing to say does not answer it.
        let app = interact_once(game(Mode::Classic), None, false);
        assert!(!app.world().resource::<Game>().answer_call);
        // The key has something to use.
        let mut g = game(Mode::Classic);
        terminal(&mut g, 1, 1.0);
        let app = interact_once(g, None, true);
        let g = app.world().resource::<Game>();
        assert_eq!((g.used_object, g.answer_call), (Some(1), false));
        // A window stops the key only in the action camera.
        for (mode, answers) in [(Mode::Action, false), (Mode::Classic, true)] {
            let mut g = game(mode);
            g.flash_window_open = true;
            let app = interact_once(g, None, true);
            assert_eq!(app.world().resource::<Game>().answer_call, answers);
        }
    }

    #[test]
    fn a_press_nobody_took_is_gone_a_frame_later() {
        use bevy::ecs::system::RunSystemOnce;
        let mut app = interact_once(game(Mode::Classic), None, true);
        assert!(app.world().resource::<Game>().answer_call);
        app.world_mut().run_system_once(interact).unwrap();
        assert!(!app.world().resource::<Game>().answer_call);
    }

    #[test]
    fn the_key_loots_the_closest_corpse_in_the_action_camera() {
        let mut g = game(Mode::Action);
        corpse(&mut g, 100);
        let app = interact_once(g, None, true);
        let g = app.world().resource::<Game>();
        assert_eq!((g.loot_request, g.answer_call), (Some(BODY), false));
    }
}
