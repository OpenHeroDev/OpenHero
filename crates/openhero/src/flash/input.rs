//! Pointer hit-testing, hotkeys, and keyboard forwarding for the Flash HUD.

use bevy::platform::collections::HashSet;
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

/// The windows a bound key or button asked for since the last frame.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct WindowPresses {
    map: bool,
    inventory: bool,
    others: Vec<input::Window>,
}

/// Takes the presses that open windows out of the game's own input. The mapper
/// has already read every device there and worked out the gamepad's modifiers,
/// so a chord never counts as its plain button. The presses are taken because
/// the frame stays as it was while a menu or a text field has the input, and
/// an old press must not count again afterwards.
fn take_window_presses(frame: &mut input::Frame) -> WindowPresses {
    let mut take = |action: input::Action| {
        let before = frame.pressed.len();
        frame.pressed.retain(|a| *a != action);
        frame.pressed.len() != before
    };
    let (map, inventory) = (take(input::Action::Map), take(input::Action::Inventory));
    let mut others = Vec::new();
    frame.pressed.retain(|a| match a {
        input::Action::Window(window) => {
            others.push(*window);
            false
        }
        _ => true,
    });
    WindowPresses {
        map,
        inventory,
        others,
    }
}

/// Whether a key that `action` is bound to went down now. The mapper does not
/// hear the keys on character select and while Preferences is open, and the key
/// of Preferences works there too.
fn key_went_down(
    keys: &ButtonInput<KeyCode>,
    profile: &input::Profile,
    action: input::Action,
) -> bool {
    let held = |name: &str| match name {
        "Ctrl" => keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]),
        "Alt" => keys.any_pressed([KeyCode::AltLeft, KeyCode::AltRight]),
        "Shift" => keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]),
        // `input::ALSO` is none that is held.
        _ => true,
    };
    profile
        .binds
        .iter()
        .filter(|(_, a)| **a == action)
        .filter_map(|(b, _)| match &b.source {
            input::Source::Key(name) => Some(name.split('+').collect::<Vec<_>>()),
            _ => None,
        })
        .any(|parts| {
            let Some((key, with)) = parts.split_last() else {
                return false;
            };
            keys.get_just_pressed().any(|k| format!("{k:?}") == *key)
                && with.iter().all(|name| held(name))
        })
}

/// Opens or closes a window as its entry in the menu bar does.
fn ask_for_window(o: &mut Overlay, window: input::Window) {
    if toggle_in_movie(o, window) {
        return;
    }
    let (command, says) = match window {
        input::Window::SaveGame | input::Window::LoadGame if o.windows.is_open(window.id()) => {
            super::custom_menus::toggle_builtin_menu(o, window.id());
            return;
        }
        input::Window::SaveGame => ("cmdOpenHeroSaveMenu", "save"),
        input::Window::LoadGame => ("cmdOpenHeroSaveMenu", "load"),
        _ => ("cmdOpenHeroMenubarSelect", window.id()),
    };
    o.local_commands
        .push((command.to_string(), vec![Value::String(says.to_string())]));
}

/// Whether the gamepad's focus is on a part of the movie, such as a button of
/// the mailbox or a slot of the quickbar. `menu_focus::flash` keeps it up to
/// date. The HUD thread says a moment late what lies under the pointer, so a
/// press on such a part does not wait for its answer.
#[derive(Resource, Debug, Default, PartialEq, Eq)]
pub(crate) struct PadOnMovie(pub(crate) bool);

/// Whether the gamepad's focus is on a part of the galaxy map. Then
/// `menu_focus::galaxy_map` presses the part, and a press of the pointer goes
/// neither to the movie nor to the map.
#[derive(Resource, Debug, Default, PartialEq, Eq)]
pub(crate) struct PadOnMap(pub(crate) bool);

/// The mouse, or the gamepad's pointer while that has the place of the mouse.
#[derive(bevy::ecs::system::SystemParam)]
pub(super) struct Hand<'w> {
    mouse: Res<'w, ButtonInput<MouseButton>>,
    wheel: Res<'w, bevy::input::mouse::AccumulatedMouseScroll>,
    pointer: Option<Res<'w, MenuPointer>>,
    on_movie: Option<Res<'w, PadOnMovie>>,
    on_map: Option<Res<'w, PadOnMap>>,
    menus: Option<Res<'w, crate::menu_focus::MenuWindows>>,
}

impl Hand<'_> {
    fn is_pad(&self) -> bool {
        self.pointer.as_deref().is_some_and(MenuPointer::is_pad)
    }

    /// In logical pixels.
    fn cursor(&self, window: &Window) -> Option<Vec2> {
        match self.pointer.as_deref() {
            Some(pointer) => pointer.cursor_logical(window),
            None => window.cursor_position(),
        }
    }

    fn buttons(&self) -> ButtonInput<MouseButton> {
        let Some(pointer) = self.pointer.as_deref().filter(|p| p.is_pad()) else {
            return self.mouse.clone();
        };
        pad_buttons([MouseButton::Left, MouseButton::Right].map(|button| {
            let edge = Edge {
                down: pointer.pressed(&self.mouse, button),
                pressed: pointer.just_pressed(&self.mouse, button),
                released: pointer.just_released(&self.mouse, button),
            };
            (button, edge)
        }))
    }

    fn scroll(&self) -> bevy::input::mouse::AccumulatedMouseScroll {
        match self.pointer.as_deref() {
            Some(pointer) => pointer.scroll(&self.wheel),
            None => *self.wheel,
        }
    }

    fn on_movie_part(&self) -> bool {
        self.is_pad() && self.on_movie.as_deref().is_some_and(|on| on.0)
    }

    fn on_map_part(&self) -> bool {
        self.is_pad() && self.on_map.as_deref().is_some_and(|on| on.0)
    }

    fn cursor_physical(&self, window: &Window) -> Option<Vec2> {
        match self.pointer.as_deref() {
            Some(pointer) => pointer.cursor_physical(window),
            None => window.physical_cursor_position(),
        }
    }

    /// Whether the pointer is on the on-screen keyboard or on the list of
    /// options, which both lie above the movie.
    fn on_overlay(&self, window: &Window) -> bool {
        let at = self.cursor_physical(window);
        self.menus.as_deref().is_some_and(|menus| {
            menus.iter().any(|w| {
                (w.layer == crate::menu_focus::Layer::Keyboard || w.id == *"openhero_options")
                    && at.zip(w.rect).is_some_and(|(at, r)| r.contains(at))
            })
        })
    }

    /// B put a carried icon back this frame.
    fn was_cancelled(&self) -> bool {
        self.pointer
            .as_deref()
            .is_some_and(|p| p.is_pad() && p.was_cancelled())
    }
}

/// The gamepad's two buttons in the form of the mouse's.
fn pad_buttons(edges: [(MouseButton, Edge); 2]) -> ButtonInput<MouseButton> {
    let mut buttons = ButtonInput::default();
    for (button, edge) in edges {
        if edge.released || (edge.down && !edge.pressed) {
            buttons.press(button);
        }
    }
    // What was down before this frame did not go down in it.
    buttons.clear();
    for (button, edge) in edges {
        if edge.pressed {
            buttons.press(button);
        }
        if edge.released {
            buttons.release(button);
        }
    }
    buttons
}

/// Turns the wheel by `lines`, up positive, over a point of the movie in
/// physical pixels. The pointer goes back to its own place in the next frame.
pub(crate) fn wheel_at(o: &mut Overlay, (x, y): (f64, f64), lines: f64) {
    if o.held {
        return;
    }
    o.thread.mouse(flash_hud::Mouse::Move { x, y });
    o.thread.mouse(flash_hud::Mouse::Wheel(lines));
    o.cursor = None;
}

/// Clicks a point of the movie, in physical pixels, that the focus is not on.
/// False while a button is down, because the movie knows only one press.
pub(crate) fn click_at(o: &mut Overlay, (x, y): (f64, f64)) -> bool {
    if o.held {
        return false;
    }
    for step in click_steps((x, y)) {
        o.thread.mouse(step);
    }
    o.cursor = None;
    true
}

/// A left click. The movie has to hear of the place before the press.
fn click_steps((x, y): (f64, f64)) -> [flash_hud::Mouse; 3] {
    let right = false;
    [
        flash_hud::Mouse::Move { x, y },
        flash_hud::Mouse::Down { x, y, right },
        flash_hud::Mouse::Up { x, y, right },
    ]
}

/// Whether the movie shows its first two quickbars. The tactical style puts
/// them away, and then the first bar on the screen is not the first bar.
pub(crate) fn shows_main_bars(o: &Overlay) -> bool {
    !o.tactical_layout.bars_away()
}

/// A key of the on-screen keyboard that writes nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FieldKey {
    Backspace,
    Left,
    Right,
}

impl FieldKey {
    fn code(self) -> flash_hud::TextControlCode {
        use flash_hud::TextControlCode as Code;
        match self {
            Self::Backspace => Code::Backspace,
            Self::Left => Code::MoveLeft,
            Self::Right => Code::MoveRight,
        }
    }
}

/// Writes `text` at the cursor of the movie's text field, as the real
/// keyboard does. False when no field of the movie has the keys.
pub(crate) fn type_in_field(o: &Overlay, text: &str) -> bool {
    if !o.thread.text_focused() {
        return false;
    }
    for ch in text.chars().filter(|ch| !ch.is_control()) {
        o.thread.key(flash_hud::KeyInput::Text(ch));
    }
    true
}

/// Presses a key that edits the movie's text field.
pub(crate) fn press_field_key(o: &Overlay, key: FieldKey) -> bool {
    let focused = o.thread.text_focused();
    if focused {
        o.thread.key(flash_hud::KeyInput::Control(key.code()));
    }
    focused
}

/// Presses Enter in the movie's text field. That starts a search or sends a
/// line of chat, and ends the typing.
pub(crate) fn accept_field(o: &Overlay) -> bool {
    let focused = o.thread.text_focused();
    if focused && let Some(enter) = bevy_key_to_ruffle(KeyCode::Enter) {
        o.thread.key(flash_hud::KeyInput::Down(enter));
        o.thread.key(flash_hud::KeyInput::Up(enter));
    }
    focused
}

/// Takes the keys from the movie's text field and keeps what it holds. The
/// movie only hears Escape come up. If it heard the key go down, it could
/// close the window around the field too.
pub(crate) fn leave_field(o: &Overlay) -> bool {
    let focused = o.thread.text_focused();
    if focused && let Some(escape) = bevy_key_to_ruffle(KeyCode::Escape) {
        o.thread.key(flash_hud::KeyInput::Up(escape));
    }
    focused
}

/// What the Yes of the question about a mission calls.
const CONFIRM_QUEST: &str = "cmdOpenHeroConfirmMissionCommand";
/// What its No calls.
const CANCEL_QUEST: &str = "cmdOpenHeroCancelMissionCommand";
/// How long after a press of the gamepad a command still comes from it.
const PAD_PRESS_LASTS: std::time::Duration = std::time::Duration::from_secs(2);

/// Abandoning or resetting a mission, asked for with a gamepad.
struct QuestAsk {
    /// When the gamepad last pressed something in the movie.
    pad_press: Option<std::time::Instant>,
    /// The command that waits for a Yes.
    waiting: Option<(String, Vec<Value>)>,
}

static QUEST_ASK: std::sync::Mutex<QuestAsk> = std::sync::Mutex::new(QuestAsk {
    pad_press: None,
    waiting: None,
});

/// What becomes of a command of the movie.
#[derive(Debug, PartialEq)]
enum Settled {
    Run(String, Vec<Value>),
    /// The player has to answer this first. It is a title and a message.
    Ask([&'static str; 2]),
    Nothing,
}

impl QuestAsk {
    fn settle(&mut self, name: String, args: Vec<Value>, now: std::time::Instant) -> Settled {
        let question = match name.as_str() {
            CONFIRM_QUEST => {
                return match self.waiting.take() {
                    Some((name, args)) => Settled::Run(name, args),
                    None => Settled::Nothing,
                };
            }
            CANCEL_QUEST => {
                self.waiting = None;
                return Settled::Nothing;
            }
            "cmdAbandonQuest" => [
                "Abandon Mission",
                "Do you want to abandon this mission? You will lose your progress in it.",
            ],
            "cmdResetQuest" => [
                "Reset Mission",
                "Do you want to reset this mission? It will start again from its first step.",
            ],
            _ => return Settled::Run(name, args),
        };
        let by_pad = self
            .pad_press
            .is_some_and(|at| now.saturating_duration_since(at) < PAD_PRESS_LASTS);
        if !by_pad {
            return Settled::Run(name, args);
        }
        self.waiting = Some((name, args));
        Settled::Ask(question)
    }
}

/// Asks before a mission is abandoned or reset with a gamepad, where one
/// wrong press is enough. The mouse acts at once, as before. Every command of
/// the movie goes through here, and what comes back has to be carried out.
pub(super) fn settle_quest_command(
    thread: &flash_hud::HudThread,
    name: String,
    args: Vec<Value>,
) -> Option<(String, Vec<Value>)> {
    let settled = QUEST_ASK.lock().unwrap_or_else(|e| e.into_inner()).settle(
        name,
        args,
        std::time::Instant::now(),
    );
    match settled {
        Settled::Run(name, args) => Some((name, args)),
        Settled::Nothing => None,
        Settled::Ask([title, message]) => {
            let text = |t: &str| Value::String(t.to_string());
            thread.invoke_function(
                "displayDialog",
                vec![
                    text(title),
                    text(message),
                    text("Yes"),
                    text(CONFIRM_QUEST),
                    Value::Number(0.0),
                    text("No"),
                    text(CANCEL_QUEST),
                    Value::Number(0.0),
                    Value::Bool(true),
                ],
            );
            None
        }
    }
}

/// A page of the mission log's window that a key or a button opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LogPage {
    Missions,
    Codex,
}

/// The page asked for last.
static LOG_PAGE: std::sync::Mutex<LogPage> = std::sync::Mutex::new(LogPage::Missions);

/// The option that says which page the window shows, set to `page`. The movie
/// follows the option only when it changes, and a click on a tab does not
/// change it. So it is set to the other page first.
fn log_page_option(page: LogPage) -> Vec<Value> {
    let (other, wanted) = match page {
        LogPage::Missions => (4.0, 0.0),
        LogPage::Codex => (0.0, 4.0),
    };
    let name = || Value::String("GUI_LogWindowSelectedTab".to_string());
    vec![Value::List(vec![
        name(),
        Value::Number(other),
        name(),
        Value::Number(wanted),
    ])]
}

/// The page that shows, from the parts of the window. `None` when they do not
/// say, as while the mouse is in use and nobody asked for the parts.
fn log_page_of<'a>(mut paths: impl Iterator<Item = &'a str>) -> Option<LogPage> {
    paths.find_map(|path| {
        if path.contains("mc_contCodexTreeView") || path.contains("mc_journalView") {
            Some(LogPage::Codex)
        } else if path.contains("pnlMissions") {
            Some(LogPage::Missions)
        } else {
            None
        }
    })
}

/// Opens the mission log's window at `page`, turns to that page, or closes
/// the window when the page shows already.
fn toggle_log(o: &mut Overlay, page: LogPage) {
    let parts = o.thread.parts();
    let in_log = parts.window.as_ref().is_some_and(|w| w.id == "LogWindow");
    let seen = in_log.then(|| log_page_of(parts.parts.iter().map(|p| p.path.as_str())));
    let mut asked = LOG_PAGE.lock().unwrap_or_else(|e| e.into_inner());
    if o.mission_log_open && seen.flatten().unwrap_or(*asked) == page {
        o.mission_log_open = false;
        o.open_panel("onChangedMissionLogEnabled", vec![Value::Bool(false)]);
        return;
    }
    *asked = page;
    o.mission_log_open = true;
    o.open_panel("onChangedGUIOptions", log_page_option(page));
    let event = match page {
        LogPage::Missions => "onChangedMissionLogEnabled",
        LogPage::Codex => "onShowCodexWindow",
    };
    o.open_panel(event, vec![Value::Bool(true)]);
    o.schedule_panel_sync();
}

/// Opens the mission log at the missions, or closes it when they show.
pub(super) fn toggle_mission_log(o: &mut Overlay) {
    toggle_log(o, LogPage::Missions);
}

/// Whether the movie has this window open. It says so with a short delay.
fn movie_shows(o: &Overlay, id: &str) -> bool {
    o.thread.open_windows().iter().any(|w| w.id == id)
}

/// Closes the companions window.
pub(crate) fn close_companions(o: &mut Overlay) {
    o.alliance_open = false;
    let event = "onChangedAllianceWindowEnabled";
    o.open_panel(event, vec![Value::Bool(false)]);
}

/// Keeps `alliance_open` right when the movie opens or closes the companions
/// window by itself, as its X button does. `shown` is what it showed before.
pub(crate) fn follow_companions(o: &mut Overlay, shown: &mut bool) {
    let shows = movie_shows(o, "AllianceWindow");
    if shows != *shown {
        o.alliance_open = shows;
        *shown = shows;
    }
}

/// Opens or closes a window of SWTOR's movie that the menu bar does not open.
/// False when `window` is another one.
fn toggle_in_movie(o: &mut Overlay, window: input::Window) -> bool {
    match window {
        input::Window::Companions => {
            o.alliance_open = !movie_shows(o, "AllianceWindow");
            let open = o.alliance_open;
            o.open_panel("onChangedAllianceWindowEnabled", vec![Value::Bool(open)]);
            if open {
                o.schedule_panel_sync();
            }
        }
        input::Window::Mail => {
            let open = !movie_shows(o, "Mail");
            o.thread
                .invoke("setShowMailWindow", vec![Value::Bool(open)]);
        }
        input::Window::Collections => {
            let open = !movie_shows(o, "CollectionsWindow");
            o.thread.invoke(
                "onChangedGuiCollectionsWindowEnabled",
                vec![Value::Bool(open)],
            );
        }
        input::Window::Codex => toggle_log(o, LogPage::Codex),
        _ => return false,
    }
    true
}

use super::galaxy_map::{MapWindow, types::MapInput};
use super::panels_sync::{build_dialog, build_hotkeys, build_options, options_fingerprint};
use super::render::{SOLID_ALPHA, SharedHudGpuBridge};
use super::{Overlay, commands as hud_commands, flytext_ui, galaxy_map_ui, inventory_ui};
use crate::menu_focus::{Edge, MenuPointer};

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
    hand: Hand,
    mut prefs_key: Local<Option<std::time::Instant>>,
    windows: Query<(&Window, &bevy::window::CursorOptions), With<PrimaryWindow>>,
    picker: Option<Res<viewer::chooser::Picker>>,
    // The enemy spawner's list while it is open (`EnemyList`, every enemy
    // record, is there from an area's load on and took the keys for good).
    enemy_list: Option<Res<crate::spawner::EnemyPicker>>,
    gpu_bridge: Res<SharedHudGpuBridge>,
    mut flytext: ResMut<flytext_ui::FlytextState>,
    mut inventory: ResMut<inventory_ui::PlayerInventory>,
    mut cmd_ctx: hud_commands::CommandContext,
    (rust_frames, size_bars): (
        Option<Res<super::window_frame::RustWindowFrames>>,
        Option<Res<super::size_bar::SizeBars>>,
    ),
) {
    let asked = take_window_presses(&mut game.frame);
    let (mouse, wheel) = (hand.buttons(), hand.scroll());
    let pad = hand.is_pad();
    let on_part = hand.on_movie_part();
    let on_map = hand.on_map_part();
    if crate::ccs::active() && !game.flash_prefs_open {
        return;
    }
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
        // No other window opens on top of the galaxy map ([`map_keys`]).
        && (!overlay.galaxy_map_open || galaxy_map_ui::uses_movie())
        // SWTOR's own windows, rebuilt, leave the keys to the game, as
        // the movies do.
        && !overlay.windows.any_custom_open_besides(&super::game_windows::GAME_KEY_IDS);
    // Keys a test script pressed while a field has the focus went to the
    // field, as typed ones do: none waits to run later.
    if overlay.typing()
        && let Ok(mut k) = SCRIPTED_KEYS.lock()
    {
        k.clear();
    }
    if free_keys {
        let schedule_sync = |overlay: &mut Overlay| {
            overlay.schedule_panel_sync();
        };
        let mut windows = asked.others.clone();
        windows.retain(|w| *w != input::Window::Preferences);
        for (key, window) in [
            (KeyCode::KeyC, input::Window::CharacterSheet),
            (KeyCode::KeyL, input::Window::MissionLog),
        ] {
            if scripted(key) {
                windows.push(window);
            }
        }
        for window in windows {
            ask_for_window(&mut overlay, window);
        }
        if asked.inventory || scripted(KeyCode::KeyB) {
            super::sheet_ui::toggle(&mut overlay, super::sheet_ui::Which::Inventory);
        }
        if asked.map || scripted(KeyCode::KeyM) {
            overlay.map_open = !overlay.map_open;
            let open = overlay.map_open;
            overlay.open_panel("showWorldMap", vec![Value::Bool(open)]);
            if overlay.map_open {
                schedule_sync(&mut overlay);
            }
        }
    }
    let preferences = input::Action::Window(input::Window::Preferences);
    let by_key = key_went_down(
        &keys,
        &game.mapper.profiles[input::options::KEYBOARD],
        preferences,
    );
    // The mapper tells of the same key a frame later.
    let told = prefs_key.is_some_and(|at| at.elapsed() < std::time::Duration::from_millis(250));
    let by_button = asked.others.contains(&input::Window::Preferences) && !told;
    if by_key {
        *prefs_key = Some(std::time::Instant::now());
    }
    if !overlay.typing() && (by_key || by_button) {
        super::preferences_ui::toggle(&mut overlay, &mut game);
    }
    let o = &mut *overlay;
    hud_commands::drain_hud_commands(
        &mut commands,
        o,
        &mut game,
        &mut flytext,
        &mut inventory,
        &mut cmd_ctx,
    );
    if o.world_drop_due
        .is_some_and(|t| std::time::Instant::now() >= t)
    {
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
    if super::preferences_ui::covers_select(&game) {
        // The window has the mouse, and what is beside it gets nothing.
        for up in ups_outside(o.held, &mouse) {
            o.thread.mouse(up);
        }
        if o.cursor.take().is_some() {
            o.thread.mouse(flash_hud::Mouse::Leave);
        }
        o.held = false;
        o.press_at = None;
        game.hud_pointer = true;
        return;
    }
    let sx = f64::from(o.size.0) / f64::from(window.width().max(1.0));
    let sy = f64::from(o.size.1) / f64::from(window.height().max(1.0));
    // The gamepad's focus hides the mouse cursor and takes its place.
    let has_cursor = cursor.visible || pad;
    let at = hand
        .cursor(window)
        .filter(|_| has_cursor && o.shown && !game.hud_out_of_sight())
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
    let in_char_select_play_dock = !modal_open
        && crate::charselect::active()
        && dock
            .char_select_play_rect
            .and_then(|raw| super::docks::char_select_play_dock_rect(raw, o.size))
            .is_some_and(|[x0, y0, x1, y1]| {
                x >= f64::from(x0) && x <= f64::from(x1) && y >= f64::from(y0) && y <= f64::from(y1)
            });
    let cursor_logical = hand.cursor(window).filter(|_| has_cursor && o.shown);
    let pressing_any = mouse.just_pressed(MouseButton::Left)
        || mouse.just_pressed(MouseButton::Right)
        || mouse.just_pressed(MouseButton::Middle);
    let any_pressed = mouse.pressed(MouseButton::Left)
        || mouse.pressed(MouseButton::Right)
        || mouse.pressed(MouseButton::Middle);
    let world_drag_active = !game.hud_pointer && !o.held && !pressing_any && any_pressed;
    let in_rust_frame = rust_frames.as_deref().is_some_and(|rf| {
        rf.is_dragging()
            || (!world_drag_active
                && cursor_logical.is_some_and(|pos| rf.covers_point_visible(pos, modal_open)))
    });
    let nx = (x / f64::from(o.size.0.max(1))) as f32;
    let ny = (y / f64::from(o.size.1.max(1))) as f32;
    let in_tactical = !modal_open && !world_drag_active && super::tactical_ui::covers(o, nx, ny);
    let on_size_bar = !world_drag_active
        && size_bars
            .as_deref()
            .is_some_and(|bars| bars.has_mouse(cursor_logical));
    let in_overlay = !world_drag_active && hand.on_overlay(window);
    let in_dock =
        in_char_select_play_dock || in_rust_frame || on_size_bar || in_tactical || in_overlay;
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
    // The gamepad's pointer jumps to a part and presses it in one frame, so
    // the movie always hears of the place before the press.
    if cursor_moved || (pad && pressing_any) {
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
    let mut over = !world_drag && !on_map && (solid || o.held || on_part);
    // A press or wheel scroll is decided non-blockingly by the lock-free
    // Z-ordered hit-test rect list (`WindowHitRect`s) and cached `solid` state.
    if pressing && !o.held && !on_map {
        let lx = flash_hud::PhysicalPx::new(x as f32).to_logical(o.scale_factor);
        let ly = flash_hud::PhysicalPx::new(y as f32).to_logical(o.scale_factor);
        if o.thread.hit_test_rects(lx, ly) {
            over = true;
        }
    } else if wheel.delta.y != 0.0 && !o.held && !world_drag {
        let lx = flash_hud::PhysicalPx::new(x as f32).to_logical(o.scale_factor);
        let ly = flash_hud::PhysicalPx::new(y as f32).to_logical(o.scale_factor);
        if o.thread.hit_test_rects(lx, ly) {
            over = true;
        }
    }
    if pressing_any && let Ok(mut ask) = QUEST_ASK.lock() {
        ask.pad_press = (pad && over).then(std::time::Instant::now);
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
                && !on_part
                && (x - px).hypot(y - py) > 4.0
            {
                o.world_drop_due =
                    Some(std::time::Instant::now() + std::time::Duration::from_millis(400));
            }
        }
    }
    // B took the icon back to where it came from. The movie counts that as an
    // icon picked up with one click, which would stay on the pointer.
    if hand.was_cancelled() && o.drag_source.take().is_some() {
        o.world_drop_due = None;
        o.thread.invoke("setDragger", vec![Value::Null]);
        o.thread.invoke("onGameClick", vec![]);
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
    // Nor does it get a drag that began in the character sheet or the bag.
    game.hud_pointer = over || o.sheet_drag || o.panel_drag;
    if !mouse.pressed(MouseButton::Left)
        && !mouse.pressed(MouseButton::Right)
        && !mouse.pressed(MouseButton::Middle)
    {
        o.held = false;
    }
}

/// Hands the mouse, or the gamepad's pointer, to the galaxy map while nothing
/// above the map takes it. It runs after [`pointer`], which finds out whether
/// the HUD or one of the docked windows does. The world gets nothing of the
/// mouse while the map is open.
pub(super) fn map_pointer(
    overlay: Res<Overlay>,
    mut game: ResMut<crate::Game>,
    hand: Hand,
    windows: Query<(&Window, &bevy::window::CursorOptions), With<PrimaryWindow>>,
    mut map: ResMut<MapWindow>,
    mut held: Local<bool>,
    mut turned: Local<f32>,
) {
    if !map.is_open() {
        *held = false;
        *turned = 0.0;
        return;
    }
    let at = windows
        .single()
        .ok()
        .filter(|(_, cursor)| cursor.visible || hand.is_pad())
        .filter(|_| overlay.shown && !game.hud_out_of_sight())
        .and_then(|(window, _)| hand.cursor_physical(window));
    let inputs = map_inputs(
        at,
        &hand.buttons(),
        whole_notches(&hand.scroll(), &mut turned),
        game.hud_pointer,
        hand.on_map_part(),
        &mut held,
    );
    for input in inputs {
        map.input(input);
    }
    game.hud_pointer = true;
}

/// The whole wheel notches in this frame's scrolling. Touchpads and fine wheels
/// send pixels or parts of a notch, and `left` keeps what does not yet make a
/// whole one. 100 pixels are a notch, as for the camera.
fn whole_notches(scroll: &bevy::input::mouse::AccumulatedMouseScroll, left: &mut f32) -> f32 {
    let step = match scroll.unit {
        bevy::input::mouse::MouseScrollUnit::Line => scroll.delta.y,
        bevy::input::mouse::MouseScrollUnit::Pixel => scroll.delta.y / 100.0,
    };
    // Turning back starts again.
    if step * *left < 0.0 {
        *left = 0.0;
    }
    *left += step;
    let whole = left.trunc();
    *left -= whole;
    whole
}

/// What the galaxy map hears of the pointer at `at` in this frame. `taken` says
/// that something above the map has the pointer, and `focused` that the
/// gamepad's focus presses the map's parts. A drag that began on the map stays
/// with it until the button is up, so `held` is kept between frames.
fn map_inputs(
    at: Option<Vec2>,
    mouse: &ButtonInput<MouseButton>,
    notches: f32,
    taken: bool,
    focused: bool,
    held: &mut bool,
) -> Vec<MapInput> {
    let Some(at) = at.filter(|_| *held || !taken) else {
        *held = false;
        return vec![MapInput::Leave];
    };
    let mut out = vec![MapInput::Move(at)];
    if mouse.just_pressed(MouseButton::Left) && !focused {
        out.push(MapInput::Press(at));
        *held = true;
    }
    if *held && !mouse.pressed(MouseButton::Left) {
        out.push(MapInput::Release(at));
        *held = false;
    }
    if notches != 0.0 {
        out.push(MapInput::Wheel(at, notches));
    }
    out
}

/// The keyboard while the galaxy map is open. Nothing that moves the player or
/// fights hears a key, as on SWTOR's map. Escape goes back, the key of the
/// galaxy map closes it, and the key of the world map shows that in its place.
/// The keys of the other windows do nothing, because such a window would lie
/// on top of the map. Chat still takes letters, and the key of Preferences
/// works as everywhere ([`pointer`]).
pub(super) fn map_keys(
    overlay: Res<Overlay>,
    keys: Res<ButtonInput<KeyCode>>,
    mut game: ResMut<crate::Game>,
    mut state: ResMut<openhero_state::FlashInputState>,
) {
    if !overlay.galaxy_map_open || galaxy_map_ui::uses_movie() || game.talk.is_some() {
        return;
    }
    // Abilities that were clicked on the quickbar just before.
    game.hud_clicks.clear();
    if state.typing {
        return;
    }
    // This holds back the same input as a text field does.
    state.typing = true;
    let profile = &game.mapper.profiles[input::options::KEYBOARD];
    let went = |action| key_went_down(&keys, profile, action);
    let escape = keys.just_pressed(KeyCode::Escape) || went(input::Action::Menu);
    let galaxy_map = went(input::Action::Window(input::Window::GalaxyMap));
    let world_map = went(input::Action::Map);
    if escape {
        game.escape = true;
    } else if game.flash_prefs_open {
        // Preferences lie above the map.
    } else if galaxy_map {
        galaxy_map_ui::toggle();
    } else if world_map {
        galaxy_map_ui::show_world_map();
    }
}

/// What ends a press the movie still holds when the mouse is taken from it:
/// the button comes up off the stage, so nothing counts as clicked.
fn ups_outside(held: bool, mouse: &ButtonInput<MouseButton>) -> Vec<flash_hud::Mouse> {
    let (x, y) = (-1.0, -1.0);
    [
        (
            MouseButton::Left,
            flash_hud::Mouse::Up { x, y, right: false },
        ),
        (
            MouseButton::Right,
            flash_hud::Mouse::Up { x, y, right: true },
        ),
        (MouseButton::Middle, flash_hud::Mouse::MiddleUp { x, y }),
    ]
    .into_iter()
    .filter(|(button, _)| held && (mouse.pressed(*button) || mouse.just_released(*button)))
    .map(|(_, up)| up)
    .collect()
}

/// Reconciles shipped game window booleans with `WindowRegistry`'s ordered Escape stack.
pub(super) fn reconcile_shipped_windows(
    o: &mut Overlay,
    _g: &crate::Game,
    taxi_open: bool,
    elevator_open: bool,
    rewards_open: bool,
) {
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
    o.windows
        .reconcile_shipped_escape("__shipped:taxi", taxi_open);
    o.windows
        .reconcile_shipped_escape("__shipped:elevator", elevator_open);
    o.windows
        .reconcile_shipped_escape("__shipped:pending_rewards", rewards_open);
}

/// Whether the interface needs the mouse. `others` are the windows that
/// neither the registry nor the movie knows. A button that closes its window
/// may leave a command that opens the next one, so a state that `was` true
/// stays true while such a command is `waiting`.
fn interface_needs_mouse(
    was: bool,
    waiting: bool,
    windows: &super::WindowRegistry,
    others: &[bool],
) -> bool {
    windows.needs_mouse() || others.contains(&true) || (was && waiting)
}

/// Whether this is the name of a window that the player opens and closes. The
/// parts of the HUD are none, even if one of them has a button to close it.
fn is_own_window(name: &str) -> bool {
    name.ends_with("Window")
        || flash_hud::is_clicked_window(name)
        || OWN_WINDOWS.iter().any(|(_, names)| names.contains(&name))
}

/// SWTOR's own windows that the client opens and closes, by the names that the
/// movie has for them.
const OWN_WINDOWS: [(&str, &[&str]); 3] = [
    ("mission_log", &["LogWindow", "MissionLogWindow"]),
    ("ship", &["ShipSheet", "ShipWindow"]),
    ("crew_skills", &["CrewWindow"]),
];

/// The windows of SWTOR's that are open on the screen, those that the movie
/// opened by itself too.
fn own_windows(thread: &flash_hud::HudThread) -> Vec<flash_hud::SizedWindow> {
    let mut open = thread.sized_windows().to_vec();
    open.retain(|w| is_own_window(&w.name));
    open
}

/// The mission log opens on a click in the tracker, and no message says so. Once
/// it has been on the screen for a moment, longer than it takes to close, its
/// key and Escape close it like one that they opened.
fn follow_own_windows(o: &mut Overlay, since: &mut Option<std::time::Instant>) {
    let open = own_windows(&o.thread);
    let shows = |window: &str| {
        OWN_WINDOWS
            .iter()
            .filter(|(id, _)| *id == window)
            .any(|(_, names)| open.iter().any(|w| names.contains(&w.name.as_str())))
    };
    let mission_log = !o.mission_log_open && shows("mission_log");
    let ship = !o.ship_open && shows("ship");
    let crew_skills = !o.crew_skills_open && shows("crew_skills");
    if !(mission_log || ship || crew_skills) {
        *since = None;
        return;
    }
    let seen = *since.get_or_insert_with(std::time::Instant::now);
    if seen.elapsed() < std::time::Duration::from_millis(600) {
        return;
    }
    *since = None;
    info!(
        "SWTOR opened a window by itself: {:?}",
        open.iter().map(|w| &w.name).collect::<Vec<_>>()
    );
    o.mission_log_open |= mission_log;
    o.ship_open |= ship;
    o.crew_skills_open |= crew_skills;
}

/// Notes whether any window, dialog, menu or list of the interface is open or
/// a text field has the keys, so it frees the mouse in the action camera. The
/// preferences window has its own flag.
pub(super) fn window_open(
    mut overlay: ResMut<Overlay>,
    mut game: ResMut<crate::Game>,
    taxi: Option<Res<crate::taxi::TaxiWindow>>,
    elevator: Option<Res<crate::elevators::ElevatorWindow>>,
    rewards: Option<Res<super::mission_reward::PendingRewards>>,
    picker: Option<Res<viewer::chooser::Picker>>,
    enemy_list: Option<Res<crate::spawner::EnemyPicker>>,
    shuttles: Option<Res<viewer_area::area_exits::ShuttlePicker>>,
    mut missed: Local<Option<std::time::Instant>>,
) {
    let taxi_open = taxi.is_some();
    let elevator_open = elevator.is_some();
    let rewards_open = rewards.is_some_and(|r| r.window_open);
    {
        let o = &mut *overlay;
        let g = &*game;
        follow_own_windows(o, &mut missed);
        reconcile_shipped_windows(o, g, taxi_open, elevator_open, rewards_open);
        let movie = o.thread.movie_windows();
        o.windows.follow_movie(movie, std::time::Instant::now());
    }
    let o = &*overlay;
    let open = interface_needs_mouse(
        game.flash_window_open,
        !o.local_commands.is_empty(),
        &o.windows,
        &[
            o.char_sheet_open,
            o.inventory_open,
            o.death_window_open,
            o.loot_open,
            o.typing(),
            picker.is_some(),
            enemy_list.is_some(),
            shuttles.is_some(),
            !own_windows(&o.thread).is_empty(),
        ],
    );
    if game.flash_window_open != open {
        game.flash_window_open = open;
    }
}

/// Clears the target for Escape. Answers whether there was one to clear, and
/// if so the press is used up.
///
/// In the action camera the crosshair picks the target again every frame, so
/// only a locked target counts there. The character last talked to is still
/// let go, but that does not use up the press, because the player did not
/// target them.
fn clear_target(g: &mut crate::Game) -> bool {
    let targeted = if g.rig.mode == play::camera::Mode::Action {
        g.soft.locked && g.soft.current.is_some()
    } else {
        g.soft.current.is_some()
            || g.picked_npc.is_some()
            || g.world
                .unit(sim::demo::PLAYER)
                .is_some_and(|u| u.target.is_some())
    };
    g.picked_npc = None;
    if targeted {
        g.soft.current = None;
        g.soft.locked = false;
        g.queued.push(play::Intent::SetTarget(None));
    }
    targeted
}

/// SWTOR's Escape, in its order: it closes only the topmost open window on
/// the Escape stack (covering both shipped game windows and custom menus with
/// `close_on_escape: true`), then clears the target, and only with nothing
/// open or targeted opens the game options (Quit Game, Logout, Preferences, ...).
/// Start on a gamepad leaves the target alone and opens the options at once.
#[allow(clippy::too_many_arguments)]
pub(super) fn escape(
    mut overlay: ResMut<Overlay>,
    mut game: ResMut<crate::Game>,
    taxi: Option<Res<crate::taxi::TaxiWindow>>,
    elevator: Option<Res<crate::elevators::ElevatorWindow>>,
    mut pending_rewards: Option<ResMut<super::mission_reward::PendingRewards>>,
    mut save_menu: Option<ResMut<crate::save_menu::SaveMenuState>>,
    picker: Option<Res<viewer::chooser::Picker>>,
    enemy_list: Option<Res<crate::spawner::EnemyPicker>>,
    mut rust_frames: Option<ResMut<super::window_frame::RustWindowFrames>>,
    keys: Res<ButtonInput<KeyCode>>,
    focus: Option<Res<crate::menu_focus::MenuFocus>>,
) {
    if !std::mem::take(&mut game.escape) {
        return;
    }
    if super::preferences_ui::covers_select(&game) {
        // The movie behind the window does not get the key, so a dialog it has
        // open waits. While a binding is made the press belongs to that.
        if !overlay.prefs_typing {
            super::preferences_ui::close(&mut overlay, &mut game);
        }
        return;
    }
    let _ = &mut save_menu;
    // Map picker and enemy spawner handle Escape themselves (clearing search
    // filter first, then closing the picker, which hides the Flash shell).
    if picker.is_some() || enemy_list.is_some() || (crate::ccs::active() && !game.flash_prefs_open)
    {
        return;
    }
    let o = &mut *overlay;
    // When a Flash TextInput/SearchBar or Bevy Wardrobe text box holds focus,
    // Escape blurs the field instead of closing the window.
    if o.typing() {
        return;
    }
    // The movie closes a dialog by itself when the Escape key is pressed. Its
    // state is the one from the last frame, because the HUD thread may already
    // have closed the dialog for this same press. The gamepad's button and
    // another key bound to Menu do not reach the movie, so it is told.
    if o.windows.dialog_open() {
        if o.windows.movie.dialog && !keys.just_pressed(KeyCode::Escape) {
            o.thread.invoke_function("onHandleGUICancel", vec![]);
        }
        return;
    }
    let g = &mut *game;
    let taxi_open = taxi.is_some();
    let elevator_open = elevator.is_some();
    let rewards_open = pending_rewards.as_deref().is_some_and(|r| r.window_open);
    reconcile_shipped_windows(o, g, taxi_open, elevator_open, rewards_open);

    // A modal custom menu with `close_on_escape: false` blocks Escape fallthrough.
    if o.windows.has_blocking_modal() {
        return;
    }

    if let Some(top_id) = o.windows.pop_topmost_escape() {
        match top_id.as_str() {
            "__shipped:mission_log" => {
                o.mission_log_open = false;
                o.thread
                    .invoke("onChangedMissionLogEnabled", vec![Value::Bool(false)]);
            }
            "__shipped:map" => {
                o.map_open = false;
                o.thread.invoke("showWorldMap", vec![Value::Bool(false)]);
            }
            "__shipped:galaxy_map" => galaxy_map_ui::cancel(),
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
            "__shipped:pending_rewards" => {
                if let Some(ref mut pr) = pending_rewards {
                    pr.dismiss(&o.thread);
                }
            }
            custom_or_registered => {
                if super::custom_menus::is_builtin_custom_menu(custom_or_registered) {
                    if let Some(rf) = rust_frames.as_deref_mut() {
                        rf.close(custom_or_registered);
                    }
                    crate::ui_sound::request("play_gui_interface_generalwindowclose");
                    if custom_or_registered == super::preferences_ui::PREFERENCES_ID {
                        super::preferences_ui::close(o, g);
                    }
                    return;
                }
                let entry_info = o
                    .windows
                    .iter_entries()
                    .find(|w| w.id == custom_or_registered)
                    .map(|w| (w.is_custom, w.toggle_event.clone()));
                if let Some((is_custom, toggle_event)) = entry_info {
                    if is_custom {
                        o.thread
                            .set_custom_menu_visible(custom_or_registered, false);
                    } else if let Some(ev) = toggle_event {
                        o.thread.invoke(&ev, vec![Value::Bool(false)]);
                    }
                }
            }
        }
        return;
    }

    // The loot window is not in the order above, because the movie does not
    // count it among the windows that Escape closes.
    if o.loot_open {
        o.loot_commands
            .push(("cmdCloseLootWindow".to_string(), None));
        return;
    }
    // SWTOR's movie opens some windows by itself, such as the mission log on a
    // click in the tracker. Their own X closes those.
    if let Some(close) = own_windows(&o.thread).last().map(|w| w.close) {
        let [left, top, right, bottom] = close;
        click_at(o, ((left + right) / 2.0, (top + bottom) / 2.0));
        return;
    }
    // Start on a gamepad always opens the menu when no window is open.
    let by_pad = !keys.just_pressed(KeyCode::Escape)
        && focus.is_some_and(|f| f.device() == crate::menu_focus::MenuDevice::Pad);
    if !by_pad && clear_target(g) {
        return;
    }
    if crate::charselect::active() || g.creating {
        return;
    }
    super::game_windows::set_open(o, super::game_windows::Win::Escape, true);
}

/// Whether the movie hears of a key that went down or up. None reaches it
/// while a window `covers` it, and `kept` holds the keys pressed meanwhile, so
/// that the movie does not hear them come up after the window has closed.
fn movie_hears(
    covers: bool,
    kept: &mut HashSet<KeyCode>,
    ev: &bevy::input::keyboard::KeyboardInput,
) -> bool {
    let pressed = ev.state == bevy::input::ButtonState::Pressed;
    if covers {
        if pressed {
            kept.insert(ev.key_code);
        } else {
            kept.remove(&ev.key_code);
        }
        return false;
    }
    if pressed && ev.repeat {
        return !kept.contains(&ev.key_code);
    }
    // A new press is the movie's, whatever became of the last one's release.
    !kept.remove(&ev.key_code) || pressed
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
    mut kept: Local<HashSet<KeyCode>>,
) {
    if super::preferences_ui::covers_select(&game) {
        for ev in events.read() {
            movie_hears(true, &mut kept, ev);
        }
        return;
    }
    if !overlay.shown
        || overlay.wardrobe_typing
        || overlay.prefs_typing
        || (!game.flash_prefs_open && (game.creating || crate::ccs::active()))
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
        if !movie_hears(false, &mut kept, ev) {
            continue;
        }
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
            || overlay
                .windows
                .any_custom_open_besides(&super::game_windows::GAME_KEY_IDS);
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
    let named =
        |physical_key, name, key_location| kd(physical_key, LogicalKey::Named(name), key_location);
    let ch =
        |physical_key, c, key_location| kd(physical_key, LogicalKey::Character(c), key_location);

    Some(match key {
        KeyCode::Enter => named(PhysicalKey::Enter, NamedKey::Enter, KeyLocation::Standard),
        KeyCode::NumpadEnter => named(
            PhysicalKey::NumpadEnter,
            NamedKey::Enter,
            KeyLocation::Numpad,
        ),
        KeyCode::Escape => named(PhysicalKey::Escape, NamedKey::Escape, KeyLocation::Standard),
        KeyCode::Tab => named(PhysicalKey::Tab, NamedKey::Tab, KeyLocation::Standard),
        KeyCode::Backspace => named(
            PhysicalKey::Backspace,
            NamedKey::Backspace,
            KeyLocation::Standard,
        ),
        KeyCode::Delete => named(PhysicalKey::Delete, NamedKey::Delete, KeyLocation::Standard),
        KeyCode::Insert => named(PhysicalKey::Insert, NamedKey::Insert, KeyLocation::Standard),
        KeyCode::Home => named(PhysicalKey::Home, NamedKey::Home, KeyLocation::Standard),
        KeyCode::End => named(PhysicalKey::End, NamedKey::End, KeyLocation::Standard),
        KeyCode::PageUp => named(PhysicalKey::PageUp, NamedKey::PageUp, KeyLocation::Standard),
        KeyCode::PageDown => named(
            PhysicalKey::PageDown,
            NamedKey::PageDown,
            KeyLocation::Standard,
        ),
        KeyCode::ArrowUp => named(
            PhysicalKey::ArrowUp,
            NamedKey::ArrowUp,
            KeyLocation::Standard,
        ),
        KeyCode::ArrowDown => named(
            PhysicalKey::ArrowDown,
            NamedKey::ArrowDown,
            KeyLocation::Standard,
        ),
        KeyCode::ArrowLeft => named(
            PhysicalKey::ArrowLeft,
            NamedKey::ArrowLeft,
            KeyLocation::Standard,
        ),
        KeyCode::ArrowRight => named(
            PhysicalKey::ArrowRight,
            NamedKey::ArrowRight,
            KeyLocation::Standard,
        ),
        KeyCode::Space => ch(PhysicalKey::Space, ' ', KeyLocation::Standard),

        KeyCode::ShiftLeft => named(PhysicalKey::ShiftLeft, NamedKey::Shift, KeyLocation::Left),
        KeyCode::ShiftRight => named(PhysicalKey::ShiftRight, NamedKey::Shift, KeyLocation::Right),
        KeyCode::ControlLeft => named(
            PhysicalKey::ControlLeft,
            NamedKey::Control,
            KeyLocation::Left,
        ),
        KeyCode::ControlRight => named(
            PhysicalKey::ControlRight,
            NamedKey::Control,
            KeyLocation::Right,
        ),
        KeyCode::AltLeft => named(PhysicalKey::AltLeft, NamedKey::Alt, KeyLocation::Left),
        KeyCode::AltRight => named(PhysicalKey::AltRight, NamedKey::Alt, KeyLocation::Right),
        KeyCode::SuperLeft => named(PhysicalKey::SuperLeft, NamedKey::Super, KeyLocation::Left),
        KeyCode::SuperRight => named(PhysicalKey::SuperRight, NamedKey::Super, KeyLocation::Right),
        KeyCode::CapsLock => named(
            PhysicalKey::CapsLock,
            NamedKey::CapsLock,
            KeyLocation::Standard,
        ),
        KeyCode::NumLock => named(PhysicalKey::NumLock, NamedKey::NumLock, KeyLocation::Numpad),
        KeyCode::ScrollLock => named(
            PhysicalKey::ScrollLock,
            NamedKey::ScrollLock,
            KeyLocation::Standard,
        ),
        KeyCode::PrintScreen => named(
            PhysicalKey::PrintScreen,
            NamedKey::PrintScreen,
            KeyLocation::Standard,
        ),
        KeyCode::Pause => named(PhysicalKey::Pause, NamedKey::Pause, KeyLocation::Standard),
        KeyCode::ContextMenu => named(
            PhysicalKey::ContextMenu,
            NamedKey::ContextMenu,
            KeyLocation::Standard,
        ),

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

#[cfg(test)]
mod tests {
    use super::super::WindowRegistry;
    use super::is_own_window;
    use super::{
        CANCEL_QUEST, CONFIRM_QUEST, Edge, LogPage, PAD_PRESS_LASTS, QuestAsk, Settled,
        WindowPresses, clear_target, click_steps, interface_needs_mouse, key_went_down,
        log_page_of, log_page_option, map_inputs, movie_hears, pad_buttons, take_window_presses,
        ups_outside,
    };
    use crate::flash::galaxy_map::types::MapInput;
    use bevy::prelude::{ButtonInput, KeyCode, MouseButton};
    use flash_hud::MovieWindows;
    use std::time::Instant;

    /// What one press of `buttons`, held down in this order, asks for.
    fn pad_press(profile: input::Profile, buttons: &[input::PadButton]) -> WindowPresses {
        let mut mapper = input::Mapper::new(vec![input::Profile::keyboard_mouse(), profile]);
        for b in buttons {
            mapper.press(input::Source::Pad(*b));
        }
        take_window_presses(&mut mapper.finish(0.016))
    }

    #[test]
    fn parts_of_a_notch_add_up() {
        use super::whole_notches;
        use bevy::input::mouse::{AccumulatedMouseScroll, MouseScrollUnit};
        use bevy::math::Vec2;
        let scroll = |unit, y| AccumulatedMouseScroll {
            unit,
            delta: Vec2::new(0.0, y),
        };
        let mut left = 0.0;
        let pixels = scroll(MouseScrollUnit::Pixel, 60.0);
        assert_eq!(whole_notches(&pixels, &mut left), 0.0);
        assert_eq!(whole_notches(&pixels, &mut left), 1.0);
        // Turning back does not use up what was left.
        let back = scroll(MouseScrollUnit::Line, -1.0);
        assert_eq!(whole_notches(&back, &mut left), -1.0);
        assert_eq!(left, 0.0);
    }

    #[test]
    fn the_galaxy_map_gets_the_mouse_only_where_nothing_covers_it() {
        let at = bevy::math::Vec2::new(5.0, 6.0);
        let mut mouse = ButtonInput::<MouseButton>::default();
        let mut held = false;
        let hears = |mouse: &_, taken, held: &mut bool| {
            map_inputs(Some(at), mouse, 0.0, taken, false, held)
        };
        assert_eq!(hears(&mouse, true, &mut held), [MapInput::Leave]);
        assert_eq!(hears(&mouse, false, &mut held), [MapInput::Move(at)]);
        // A press on a part of the HUD stays with the HUD.
        mouse.press(MouseButton::Left);
        assert_eq!(hears(&mouse, true, &mut held), [MapInput::Leave]);
        // A drag that began on the map goes on under the HUD.
        let press = [MapInput::Move(at), MapInput::Press(at)];
        assert_eq!(hears(&mouse, false, &mut held), press);
        mouse.clear();
        assert_eq!(hears(&mouse, true, &mut held), [MapInput::Move(at)]);
        mouse.release(MouseButton::Left);
        let release = [MapInput::Move(at), MapInput::Release(at)];
        assert_eq!(hears(&mouse, true, &mut held), release);
        assert_eq!(hears(&mouse, true, &mut held), [MapInput::Leave]);
    }

    #[test]
    fn the_galaxy_map_gets_the_wheel_and_loses_a_hidden_mouse() {
        let at = bevy::math::Vec2::new(5.0, 6.0);
        let mut mouse = ButtonInput::<MouseButton>::default();
        let mut held = false;
        let turned = map_inputs(Some(at), &mouse, -2.0, false, false, &mut held);
        assert_eq!(turned, [MapInput::Move(at), MapInput::Wheel(at, -2.0)]);
        // The focus of the gamepad presses a part by itself.
        mouse.press(MouseButton::Left);
        let focused = map_inputs(Some(at), &mouse, 0.0, false, true, &mut held);
        assert_eq!(focused, [MapInput::Move(at)]);
        held = true;
        let hidden = map_inputs(None, &mouse, 0.0, false, false, &mut held);
        assert_eq!(hidden, [MapInput::Leave]);
        assert!(!held);
    }

    #[test]
    fn a_gamepad_button_opens_and_closes_the_windows_it_is_bound_to() {
        use input::{Action, Modifiers, PadButton, Profile, Source};
        // The classic layout has the map on Select.
        let mut mapper = input::Mapper::new(vec![Profile::keyboard_mouse(), Profile::gamepad()]);
        for _ in 0..2 {
            mapper.press(Source::Pad(PadButton::Select));
            let mut frame = mapper.finish(0.016);
            assert!(take_window_presses(&mut frame).map);
            // A press counts once, also while the frame stays as it was.
            assert_eq!(take_window_presses(&mut frame), WindowPresses::default());
            mapper.release(Source::Pad(PadButton::Select));
            assert!(!take_window_presses(&mut mapper.finish(0.016)).map);
        }
        // The action layout has the inventory on LB and Select. This player
        // has moved it to Select alone and put the map in its place.
        let mut action = Profile::gamepad_action();
        action.bind(
            Source::Pad(PadButton::Select),
            Modifiers::NONE,
            Action::Inventory,
        );
        action.bind(Source::Pad(PadButton::Select), Modifiers::LB, Action::Map);
        let plain = pad_press(action.clone(), &[PadButton::Select]);
        assert!(plain.inventory && !plain.map);
        let chord = pad_press(action, &[PadButton::LeftBumper, PadButton::Select]);
        assert!(chord.map && !chord.inventory);
    }

    #[test]
    fn the_gamepad_presses_as_the_mouse_does() {
        let edge = |down, pressed, released| Edge {
            down,
            pressed,
            released,
        };
        let (left, right) = (MouseButton::Left, MouseButton::Right);
        let none = Edge::default();
        let press = pad_buttons([(left, edge(true, true, false)), (right, none)]);
        assert!(press.pressed(left) && press.just_pressed(left));
        assert!(!press.pressed(right) && !press.just_released(left));
        let hold = pad_buttons([(left, edge(true, false, false)), (right, none)]);
        assert!(hold.pressed(left) && !hold.just_pressed(left));
        let up = pad_buttons([(left, none), (right, edge(false, false, true))]);
        assert!(up.just_released(right) && !up.pressed(right));
        assert!(!up.just_pressed(right) && !up.just_released(left));
    }

    #[test]
    fn the_pointer_moves_before_it_presses() {
        use flash_hud::Mouse;
        assert!(matches!(
            click_steps((3.0, 4.0)),
            [
                Mouse::Move { .. },
                Mouse::Down { right: false, .. },
                Mouse::Up { right: false, .. },
            ]
        ));
    }

    #[test]
    fn the_codex_is_a_page_of_the_mission_log() {
        use flash_hud::Value;
        let last = |page| match &log_page_option(page)[..] {
            [Value::List(pairs)] => pairs.last().cloned(),
            _ => None,
        };
        assert_eq!(last(LogPage::Codex), Some(Value::Number(4.0)));
        assert_eq!(last(LogPage::Missions), Some(Value::Number(0.0)));
        let page = |paths: &[&str]| log_page_of(paths.iter().copied());
        let codex = "_level0.w.pnlGroup.p.mc_contCodexTreeView.mc_treeView.r1";
        assert_eq!(page(&["_level0.w.btnClose", codex]), Some(LogPage::Codex));
        let missions = "_level0.w.pnlGroup.pnlMissions.btnBar.b0";
        assert_eq!(page(&[missions]), Some(LogPage::Missions));
        assert_eq!(page(&["_level0.w.btnClose"]), None);
    }

    #[test]
    fn a_gamepad_is_asked_before_a_mission_is_abandoned() {
        use flash_hud::Value;
        let now = Instant::now();
        let mut ask = QuestAsk {
            pad_press: None,
            waiting: None,
        };
        let id = || vec![Value::Number(7.0)];
        let abandon = || "cmdAbandonQuest".to_string();
        let run = || Settled::Run(abandon(), id());
        // The mouse abandons at once.
        assert_eq!(ask.settle(abandon(), id(), now), run());
        ask.pad_press = Some(now);
        let asks = |s| matches!(s, Settled::Ask(_));
        assert!(asks(ask.settle(abandon(), id(), now)));
        assert_eq!(ask.settle(CONFIRM_QUEST.into(), vec![], now), run());
        // One Yes abandons one mission.
        let again = ask.settle(CONFIRM_QUEST.into(), vec![], now);
        assert_eq!(again, Settled::Nothing);
        // After the question was closed without an answer, it is asked again.
        assert!(asks(ask.settle(abandon(), id(), now)));
        assert!(asks(ask.settle(abandon(), id(), now)));
        ask.settle(CANCEL_QUEST.into(), vec![], now);
        let after_no = ask.settle(CONFIRM_QUEST.into(), vec![], now);
        assert_eq!(after_no, Settled::Nothing);
        // A press long ago does not count, and other commands pass.
        assert_eq!(ask.settle(abandon(), id(), now + PAD_PRESS_LASTS), run());
        let chat = ask.settle("cmdSendChat".into(), vec![], now);
        assert_eq!(chat, Settled::Run("cmdSendChat".into(), vec![]));
    }

    #[test]
    fn no_key_reaches_character_select_behind_the_preferences() {
        use bevy::input::ButtonState::{Pressed, Released};
        let mut kept = Default::default();
        let mut hears = |covers, key_code, state, repeat| {
            let ev = bevy::input::keyboard::KeyboardInput {
                key_code,
                logical_key: bevy::input::keyboard::Key::Enter,
                state,
                text: None,
                repeat,
                window: bevy::prelude::Entity::PLACEHOLDER,
            };
            movie_hears(covers, &mut kept, &ev)
        };
        assert!(hears(false, KeyCode::Tab, Pressed, false));
        assert!(hears(false, KeyCode::Tab, Released, false));
        // Enter would start the game. It is bound to something and let go.
        assert!(!hears(true, KeyCode::Enter, Pressed, false));
        assert!(!hears(true, KeyCode::Enter, Released, false));
        // Escape closes the window while it is still held.
        assert!(!hears(true, KeyCode::Escape, Pressed, false));
        assert!(!hears(false, KeyCode::Escape, Pressed, true));
        assert!(!hears(false, KeyCode::Escape, Released, false));
        // The next presses are the movie's again.
        for key in [KeyCode::Escape, KeyCode::Enter] {
            assert!(hears(false, key, Pressed, false));
            assert!(hears(false, key, Released, false));
        }
        // So is one after a release that never came.
        assert!(!hears(true, KeyCode::Enter, Pressed, false));
        assert!(hears(false, KeyCode::Enter, Pressed, false));
        assert!(hears(false, KeyCode::Enter, Released, false));
    }

    #[test]
    fn a_press_the_window_interrupts_clicks_nothing() {
        use flash_hud::Mouse;
        let mut mouse = ButtonInput::<MouseButton>::default();
        assert!(ups_outside(true, &mouse).is_empty());
        mouse.press(MouseButton::Left);
        assert!(
            ups_outside(false, &mouse).is_empty(),
            "not the movie's press"
        );
        let ups = ups_outside(true, &mouse);
        assert!(matches!(
            ups[..],
            [Mouse::Up { x, y, right: false }] if x < 0.0 && y < 0.0
        ));
    }

    #[test]
    fn a_bound_key_or_button_opens_any_window() {
        use input::{Action, Modifiers, PadButton, Profile, Source, Window};
        let mut mapper = input::Mapper::new(vec![Profile::keyboard_mouse()]);
        mapper.press(Source::Key("KeyL".into()));
        let mut frame = mapper.finish(0.016);
        frame.pressed.push(Action::WindowRing);
        let asked = take_window_presses(&mut frame);
        assert_eq!(asked.others, [Window::MissionLog]);
        assert_eq!(take_window_presses(&mut frame), WindowPresses::default());
        // The ring of windows is not opened here.
        assert_eq!(frame.pressed, [Action::WindowRing]);
        let mut pad = Profile::gamepad_action();
        pad.bind(
            Source::Pad(PadButton::Select),
            Modifiers::RB,
            Action::Window(Window::CharacterSheet),
        );
        let asked = pad_press(pad, &[PadButton::RightBumper, PadButton::Select]);
        assert_eq!(asked.others, [Window::CharacterSheet]);
        assert!(!asked.map && !asked.inventory);
    }

    #[test]
    fn the_key_of_the_preferences_closes_them_too() {
        use input::{Action, Modifiers, Profile, Source, Window};
        let preferences = Action::Window(Window::Preferences);
        let mut profile = Profile::keyboard_mouse();
        let mut keys = ButtonInput::<KeyCode>::default();
        keys.press(KeyCode::F10);
        assert!(key_went_down(&keys, &profile, preferences));
        profile.rebind(preferences, Source::Key("Alt+KeyO".into()), Modifiers::NONE);
        assert!(!key_went_down(&keys, &profile, preferences));
        keys.press(KeyCode::KeyO);
        assert!(!key_went_down(&keys, &profile, preferences));
        keys.press(KeyCode::AltLeft);
        assert!(key_went_down(&keys, &profile, preferences));
        keys.clear();
        assert!(!key_went_down(&keys, &profile, preferences), "still held");
    }

    #[test]
    fn escape_clears_a_target_the_player_chose_and_no_other() {
        use play::camera::Mode;
        let foe = play::EntityId(77);
        let mut g = crate::config::new_game(false);

        // The classic camera, which the tactical style uses too.
        g.rig.mode = Mode::Classic;
        g.soft.current = Some(foe);
        assert!(clear_target(&mut g));
        assert_eq!(g.soft.current, None);
        g.picked_npc = Some(0);
        assert!(clear_target(&mut g));
        assert_eq!(g.picked_npc, None);

        // The action camera: what the crosshair picked does not count.
        g.rig.mode = Mode::Action;
        g.queued.clear();
        g.soft.current = Some(foe);
        g.picked_npc = Some(0);
        assert!(!clear_target(&mut g));
        assert_eq!(g.soft.current, Some(foe));
        assert_eq!(g.picked_npc, None);
        assert!(g.queued.is_empty());
        // A lock does, once.
        g.soft.lock_on(foe);
        assert!(clear_target(&mut g));
        assert!(!g.soft.locked && !clear_target(&mut g));
    }

    fn needs(windows: &WindowRegistry) -> bool {
        interface_needs_mouse(false, false, windows, &[false; 7])
    }

    #[test]
    fn the_windows_of_the_movie_count_and_the_parts_of_the_hud_do_not() {
        for name in [
            "LogWindow",
            "ShipSheet",
            "Mail",
            "WorldMap",
            "MissionRewardWindow",
        ] {
            assert!(is_own_window(name), "{name}");
        }
        for name in ["QuickBar1", "HudWorldMap", "MissionTracker", "ChatPanel1"] {
            assert!(!is_own_window(name), "{name}");
        }
    }

    #[test]
    fn everything_the_movie_opens_frees_the_mouse_until_it_closes() {
        let open = [
            MovieWindows {
                dialog: true,
                ..Default::default()
            },
            MovieWindows {
                context_menu: true,
                ..Default::default()
            },
            MovieWindows {
                window: true,
                ..Default::default()
            },
        ];
        for movie in open {
            let mut windows = WindowRegistry::default();
            assert!(!needs(&windows));
            // Seeing the same state again changes nothing.
            windows.follow_movie(movie, Instant::now());
            windows.follow_movie(movie, Instant::now());
            assert!(needs(&windows), "{movie:?}");
            windows.follow_movie(MovieWindows::default(), Instant::now());
            assert!(!needs(&windows), "{movie:?}");
        }
    }

    #[test]
    fn a_window_that_escape_closes_frees_the_mouse() {
        let mut windows = WindowRegistry::default();
        windows.reconcile_shipped_escape("__shipped:map", true);
        assert!(needs(&windows));
        windows.reconcile_shipped_escape("__shipped:map", false);
        assert!(!needs(&windows));
    }

    #[test]
    fn a_registered_window_frees_the_mouse() {
        let mut windows = WindowRegistry::default();
        windows.register_rust_frame("test_window", true, true);
        assert!(!needs(&windows));
        windows.set_open("test_window", true);
        assert!(needs(&windows));
        windows.set_open("test_window", false);
        assert!(!needs(&windows));
    }

    #[test]
    fn the_warzone_invitation_frees_the_mouse() {
        let mut windows = WindowRegistry {
            warzone_invite: true,
            ..Default::default()
        };
        assert!(needs(&windows));
        windows.warzone_invite = false;
        assert!(!needs(&windows));
    }

    #[test]
    fn a_new_movie_starts_with_nothing_open() {
        // `Overlay::fresh` starts every movie with this registry.
        assert!(!needs(&WindowRegistry::default()));
    }

    #[test]
    fn each_other_window_frees_the_mouse_by_itself() {
        let windows = WindowRegistry::default();
        for i in 0..7 {
            let mut others = [false; 7];
            others[i] = true;
            assert!(interface_needs_mouse(false, false, &windows, &others));
        }
    }

    /// The Escape menu closes and leaves "cmdQuitGame" for the next frame.
    #[test]
    fn the_mouse_stays_free_between_the_menu_and_its_question() {
        let windows = WindowRegistry::default();
        assert!(interface_needs_mouse(true, true, &windows, &[]));
        assert!(!interface_needs_mouse(true, false, &windows, &[]));
        // A command alone does not free it.
        assert!(!interface_needs_mouse(false, true, &windows, &[]));
    }
}
