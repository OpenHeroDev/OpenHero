//! The on-screen keyboard: a grid of keys that writes in a text field with a
//! gamepad.
//!
//! It opens for [`MenuAct::EditText`], which comes only from a gamepad's A on
//! a target with the mark `text`. The click of that same press gives the field
//! the keys, so the keyboard waits a moment for that and then opens. The mouse
//! and a real keyboard never open it, but both can write while it is open.
//!
//! # Buttons
//!
//! | Button | Action |
//! | --- | --- |
//! | D-pad | Goes from key to key, and around the edges |
//! | A | Presses the key |
//! | X | Erases a letter. Holding it erases more. |
//! | Y | Writes a space |
//! | LB and RB | Move the cursor in the text, in a field that has one |
//! | LT | Shift: once for one capital, twice for capitals only |
//! | RT | The other page of keys |
//! | Start | Done |
//! | B | Closes the keyboard and leaves the field |
//!
//! # How the text gets to the field
//!
//! Fields made with Bevy read [`KeyboardInput`], and some of them also look at
//! `ButtonInput<KeyCode>`. [`send_strokes`] therefore writes each letter as a
//! real key's press and release, before Bevy turns these messages into the
//! state of the keys. Every reader then sees the same as with a real keyboard,
//! in the same frame, and every rule that keeps typed letters from the game
//! holds here too. This makes a letter one frame late.
//!
//! The movie's fields get their letters straight from here, with the functions
//! of `flash::input`.
//!
//! # How it ends
//!
//! Done is the Enter key. It keeps a name, and it ends a search with its text
//! kept. B is [`MenuAct::LeaveText`], which drops a new name and keeps the
//! text of a search. The area picker and the enemy spawner always read the
//! keys, and Enter would choose a row there, so both buttons only close the
//! keyboard.
//!
//! The keyboard also closes when its field loses the keys, when its window
//! closes, when a fight takes the gamepad, and when the mouse clicks beside
//! it.

use bevy::input::ButtonState;
use bevy::input::InputSystems;
use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::prelude::*;
use bevy::ui::FocusPolicy;
use bevy::window::PrimaryWindow;

use super::nav::Dir;
use super::windows::Closing;
use super::{
    Layer, MenuAct, MenuFocus, MenuFocusSet, MenuPointer, MenuPress, MenuTarget, MenuTargets,
    MenuWindows, Neighbour, OpenWindow, TargetId, TargetKey, WindowId, WindowTraits, ids,
};
use crate::flash::input::{FieldKey, accept_field, leave_field, press_field_key, type_in_field};
use crate::flash::preferences_ui::PreferencesState;
use crate::flash::{GameUiFont, GameUiFontBold, Overlay, ui_theme};

/// The keyboard's name among the windows.
pub(crate) const KEYBOARD_ID: &str = "openhero_keyboard";

/// Over every window and the list of options, and under the focus marker.
const LAYER: i32 = 45;

/// How long a field may take to get the keys after its click, in seconds. The
/// movie answers a few frames late.
const FIELD_WAIT: f32 = 0.6;
/// How many frames a field may be without the keys before the keyboard
/// closes. A window that redraws may need them.
const PATIENCE: u8 = 3;
/// How long X is held before it erases more, and the time between two letters
/// then, in seconds.
const ERASE_WAIT: f32 = 0.45;
const ERASE_EVERY: f32 = 0.07;

pub(crate) struct KeyboardPlugin;

impl Plugin for KeyboardPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Keyboard>()
            .add_message::<KeyboardInput>()
            .add_systems(PreUpdate, send_strokes.before(InputSystems))
            .add_systems(
                PreUpdate,
                take_closing
                    .after(super::drive_focus)
                    .before(super::close_windows)
                    .in_set(MenuFocusSet::Read),
            )
            .add_systems(
                PreUpdate,
                (run, leave_text, paint)
                    .chain()
                    .after(MenuFocusSet::Apply)
                    .run_if(resource_exists::<UiScale>),
            );
    }
}

// --- The keys -------------------------------------------------------------

/// What a key does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum What {
    /// Writes the first character, or the second one on the other page.
    Write(char, char),
    Shift,
    Page,
    Left,
    Right,
    Space,
    Erase,
    Done,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Page {
    #[default]
    Letters,
    Symbols,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Case {
    #[default]
    Small,
    /// The next letter is a capital.
    Once,
    /// All letters are capitals.
    Locked,
}

const LETTERS: [&str; 4] = ["1234567890", "qwertyuiop", "asdfghjkl'", "zxcvbnm,.-"];
const SYMBOLS: [&str; 4] = ["1234567890", "!?:;\"()&@#", "$%+=*/<>_'", "[]{}\\|^,.-"];

/// A key and its place. `x` and `wide` are in key widths.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Place {
    what: What,
    row: usize,
    column: usize,
    x: f32,
    wide: f32,
}

impl Place {
    fn id(&self) -> TargetId {
        TargetId::of("key", format_args!("{}-{}", self.row, self.column))
    }

    fn middle(&self) -> f32 {
        self.x + self.wide * 0.5
    }
}

const ROWS: usize = 5;
const COLUMNS: f32 = 10.0;

/// All keys, row by row. A field without a cursor has no keys to move it.
fn places(cursor: bool) -> Vec<Place> {
    let mut out = Vec::new();
    for (row, (letters, symbols)) in LETTERS.iter().zip(SYMBOLS).enumerate() {
        for (column, (a, b)) in letters.chars().zip(symbols.chars()).enumerate() {
            out.push(Place {
                what: What::Write(a, b),
                row,
                column,
                x: column as f32,
                wide: 1.0,
            });
        }
    }
    let last: &[(What, f32)] = if cursor {
        &[
            (What::Shift, 1.5),
            (What::Page, 1.5),
            (What::Left, 1.0),
            (What::Space, 2.0),
            (What::Right, 1.0),
            (What::Erase, 1.5),
            (What::Done, 1.5),
        ]
    } else {
        &[
            (What::Shift, 1.5),
            (What::Page, 1.5),
            (What::Space, 4.0),
            (What::Erase, 1.5),
            (What::Done, 1.5),
        ]
    };
    let mut x = 0.0;
    for (column, (what, wide)) in last.iter().copied().enumerate() {
        out.push(Place {
            what,
            row: ROWS - 1,
            column,
            x,
            wide,
        });
        x += wide;
    }
    out
}

/// Where the D-pad leads from a key. Every edge leads to the other side.
fn beside(all: &[Place], from: &Place, dir: Dir) -> TargetId {
    let by = dir.sign() as isize;
    let around = |at: usize, count: usize| (at as isize + by).rem_euclid(count as isize) as usize;
    let to = if dir.is_vertical() {
        let row = around(from.row, ROWS);
        // The key above or below the middle of this one.
        let off = |p: &Place| {
            let far = (p.middle() - from.middle()).abs();
            ((far - p.wide * 0.5).max(0.0), far)
        };
        all.iter().filter(|p| p.row == row).min_by(|a, b| {
            let ((gap_a, far_a), (gap_b, far_b)) = (off(a), off(b));
            gap_a.total_cmp(&gap_b).then(far_a.total_cmp(&far_b))
        })
    } else {
        let count = all.iter().filter(|p| p.row == from.row).count();
        let column = around(from.column, count);
        all.iter().find(|p| p.row == from.row && p.column == column)
    };
    to.unwrap_or(from).id()
}

// --- Typing ---------------------------------------------------------------

/// A key press for a field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stroke {
    Write(char),
    Erase,
    Left,
    Right,
    Enter,
}

impl Stroke {
    /// The key a real keyboard would report, and its text.
    fn key(self) -> (KeyCode, Key, Option<String>) {
        match self {
            Stroke::Write(' ') => (KeyCode::Space, Key::Space, Some(" ".into())),
            Stroke::Write(c) => {
                let text = c.to_string();
                (code_of(c), Key::Character(text.as_str().into()), Some(text))
            }
            Stroke::Erase => (KeyCode::Backspace, Key::Backspace, None),
            Stroke::Left => (KeyCode::ArrowLeft, Key::ArrowLeft, None),
            Stroke::Right => (KeyCode::ArrowRight, Key::ArrowRight, None),
            Stroke::Enter => (KeyCode::Enter, Key::Enter, None),
        }
    }

    /// The press and the release.
    fn messages(self, window: Entity) -> [KeyboardInput; 2] {
        let (key_code, logical_key, text) = self.key();
        [ButtonState::Pressed, ButtonState::Released].map(|state| KeyboardInput {
            key_code,
            logical_key: logical_key.clone(),
            state,
            // Only a press writes.
            text: text
                .as_deref()
                .filter(|_| state == ButtonState::Pressed)
                .map(Into::into),
            repeat: false,
            window,
        })
    }
}

/// The key of a US keyboard that writes this character.
fn code_of(c: char) -> KeyCode {
    use KeyCode as K;
    match c.to_ascii_lowercase() {
        'a' => K::KeyA,
        'b' => K::KeyB,
        'c' => K::KeyC,
        'd' => K::KeyD,
        'e' => K::KeyE,
        'f' => K::KeyF,
        'g' => K::KeyG,
        'h' => K::KeyH,
        'i' => K::KeyI,
        'j' => K::KeyJ,
        'k' => K::KeyK,
        'l' => K::KeyL,
        'm' => K::KeyM,
        'n' => K::KeyN,
        'o' => K::KeyO,
        'p' => K::KeyP,
        'q' => K::KeyQ,
        'r' => K::KeyR,
        's' => K::KeyS,
        't' => K::KeyT,
        'u' => K::KeyU,
        'v' => K::KeyV,
        'w' => K::KeyW,
        'x' => K::KeyX,
        'y' => K::KeyY,
        'z' => K::KeyZ,
        '1' | '!' => K::Digit1,
        '2' | '@' => K::Digit2,
        '3' | '#' => K::Digit3,
        '4' | '$' => K::Digit4,
        '5' | '%' => K::Digit5,
        '6' | '^' => K::Digit6,
        '7' | '&' => K::Digit7,
        '8' | '*' => K::Digit8,
        '9' | '(' => K::Digit9,
        '0' | ')' => K::Digit0,
        '-' | '_' => K::Minus,
        '=' | '+' => K::Equal,
        '[' | '{' => K::BracketLeft,
        ']' | '}' => K::BracketRight,
        '\\' | '|' => K::Backslash,
        ';' | ':' => K::Semicolon,
        '\'' | '"' => K::Quote,
        ',' | '<' => K::Comma,
        '.' | '>' => K::Period,
        '/' | '?' => K::Slash,
        ' ' => K::Space,
        _ => K::Unidentified(bevy::input::keyboard::NativeKeyCode::Unidentified),
    }
}

/// Who takes the letters of a field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Route {
    /// A window made with Bevy, which reads the keys.
    Keys,
    /// The movie.
    Movie,
}

/// How the player ends the typing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    /// Start or the Done key.
    Done,
    /// B, or a fight that takes the gamepad.
    Back,
    /// The keyboard goes and the field keeps the keys.
    Hide,
}

/// What an end does to the field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Finish {
    Nothing,
    /// The Enter key, as a message.
    Enter,
    /// [`MenuAct::LeaveText`] for the field's window.
    Leave,
    /// The Enter key, for the movie.
    AcceptMovie,
    LeaveMovie,
}

/// These two always read the keys, and Enter chooses a row there.
fn always_reads(window: &WindowId) -> bool {
    *window == *ids::AREAS || *window == *ids::SPAWNER
}

fn finish(window: &WindowId, route: Route, end: End) -> Finish {
    match (route, end) {
        (_, End::Hide) => Finish::Nothing,
        _ if always_reads(window) => Finish::Nothing,
        // Enter in a question's field presses its first button, which can be
        // Delete.
        (Route::Movie, End::Done) if *window == *ids::DIALOG => Finish::LeaveMovie,
        (Route::Movie, End::Done) => Finish::AcceptMovie,
        (Route::Movie, End::Back) => Finish::LeaveMovie,
        (Route::Keys, End::Done) => Finish::Enter,
        // The creator's name is already in place, and only Enter or Escape
        // ends its typing.
        (Route::Keys, End::Back) if *window == *ids::CHARACTER_CREATOR => Finish::Enter,
        (Route::Keys, End::Back) => Finish::Leave,
    }
}

/// The text field that A was pressed on.
#[derive(Debug, Clone, PartialEq)]
struct Field {
    key: TargetKey,
    /// In physical pixels.
    rect: Rect,
}

/// The open keyboard.
#[derive(Debug, Clone, PartialEq)]
struct Open {
    field: Field,
    page: Page,
    case: Case,
    /// How many frames the field has been without the keys.
    missing: u8,
    /// While X is held: how long until it erases again.
    erasing: Option<f32>,
}

impl Open {
    fn new(field: Field) -> Self {
        Self {
            field,
            page: Page::default(),
            case: Case::default(),
            missing: 0,
            erasing: None,
        }
    }

    /// Notes whether the field has the keys. Returns whether the keyboard may
    /// stay.
    fn watch(&mut self, has_keys: bool) -> bool {
        self.missing = if has_keys { 0 } else { self.missing + 1 };
        self.missing <= PATIENCE
    }

    fn shift(&mut self) {
        self.case = match (self.page, self.case) {
            // There are no capitals of symbols, so this asks for a letter.
            (Page::Symbols, _) | (_, Case::Small) => Case::Once,
            (_, Case::Once) => Case::Locked,
            (_, Case::Locked) => Case::Small,
        };
        self.page = Page::Letters;
    }

    fn turn_page(&mut self) {
        self.page = match self.page {
            Page::Letters => Page::Symbols,
            Page::Symbols => Page::Letters,
        };
    }

    /// The character of a key now.
    fn face(&self, letter: char, symbol: char) -> char {
        match (self.page, self.case) {
            (Page::Symbols, _) => symbol,
            (Page::Letters, Case::Small) => letter,
            (Page::Letters, _) => letter.to_ascii_uppercase(),
        }
    }

    /// Presses a key. Returns what it writes.
    fn press(&mut self, what: What) -> Option<Stroke> {
        match what {
            What::Write(a, b) => {
                let c = self.face(a, b);
                if self.case == Case::Once && c.is_ascii_alphabetic() {
                    self.case = Case::Small;
                }
                return Some(Stroke::Write(c));
            }
            What::Shift => self.shift(),
            What::Page => self.turn_page(),
            What::Left => return Some(Stroke::Left),
            What::Right => return Some(Stroke::Right),
            What::Space => return Some(Stroke::Write(' ')),
            What::Erase => return Some(Stroke::Erase),
            What::Done => {}
        }
        None
    }

    /// What is written on a key.
    fn label(&self, what: What) -> String {
        match what {
            What::Write(a, b) => self.face(a, b).to_string(),
            What::Shift if self.case == Case::Locked => "SHIFT".into(),
            What::Shift => "Shift".into(),
            What::Page if self.page == Page::Letters => "?!#".into(),
            What::Page => "abc".into(),
            What::Left => "<".into(),
            What::Right => ">".into(),
            What::Space => "Space".into(),
            What::Erase => "Erase".into(),
            What::Done => "Done".into(),
        }
    }

    /// X: whether it erases a letter in this frame.
    fn erase(&mut self, pressed: bool, down: bool, seconds: f32) -> bool {
        if pressed {
            self.erasing = Some(ERASE_WAIT);
            return true;
        }
        let Some(wait) = self.erasing.as_mut().filter(|_| down) else {
            self.erasing = None;
            return false;
        };
        *wait -= seconds;
        if *wait > 0.0 {
            return false;
        }
        *wait = ERASE_EVERY;
        true
    }
}

/// What A does on a key, for the hint bar.
fn hint(what: What) -> &'static str {
    match what {
        What::Write(..) => "Type",
        What::Shift => "Shift",
        What::Page => "Other keys",
        What::Left | What::Right => "Move the cursor",
        What::Space => "Space",
        What::Erase => "Erase",
        What::Done => "Done",
    }
}

#[derive(Resource, Default)]
struct Keyboard {
    /// A field that was clicked and has yet to get the keys, and for how long.
    waiting: Option<(Field, f32)>,
    open: Option<Open>,
    /// What B or Start asked for in this frame.
    end: Option<End>,
    /// Goes out as the keys of the next frame.
    strokes: Vec<Stroke>,
    leave: Option<MenuPress>,
    drawn: Option<Drawn>,
}

impl Keyboard {
    /// Opens for the field that waits, as soon as it has the keys.
    fn step_waiting(&mut self, has_keys: bool, seconds: f32) {
        let Some((field, waited)) = self.waiting.take() else {
            return;
        };
        if has_keys {
            self.end = None;
            self.open = Some(Open::new(field));
        } else if waited + seconds <= FIELD_WAIT {
            self.waiting = Some((field, waited + seconds));
        }
    }
}

// --- The systems ----------------------------------------------------------

/// Gives Bevy's fields what was typed in the last frame.
fn send_strokes(
    mut keyboard: ResMut<Keyboard>,
    windows: Query<Entity, With<PrimaryWindow>>,
    mut keys: MessageWriter<KeyboardInput>,
) {
    if keyboard.strokes.is_empty() {
        return;
    }
    let window = windows.single().unwrap_or(Entity::PLACEHOLDER);
    for stroke in keyboard.strokes.drain(..) {
        keys.write_batch(stroke.messages(window));
    }
}

/// Takes B and Start for the keyboard. Start would close every window below
/// it otherwise.
fn take_closing(mut keyboard: ResMut<Keyboard>, mut closing: ResMut<Closing>) {
    if keyboard.open.is_none() {
        return;
    }
    if std::mem::take(&mut closing.all) {
        keyboard.end = Some(End::Done);
    } else if closing.one.take_if(|id| *id == *KEYBOARD_ID).is_some() {
        keyboard.end = Some(End::Back);
    }
}

/// The text fields of the game.
#[derive(bevy::ecs::system::SystemParam)]
struct Fields<'w> {
    overlay: Option<Res<'w, Overlay>>,
    preferences: Option<Res<'w, PreferencesState>>,
    areas: Option<Res<'w, viewer::chooser::Picker>>,
    enemies: Option<Res<'w, crate::spawner::EnemyPicker>>,
    creator: Option<Res<'w, crate::ccs_ui::CcsUiState>>,
}

impl Fields<'_> {
    /// Who takes the letters for a field of this window now, or nobody.
    fn route(&self, window: &WindowId) -> Option<Route> {
        if always_reads(window) {
            return Some(Route::Keys);
        }
        if *window == *ids::CHARACTER_CREATOR
            && self.creator.as_deref().is_some_and(|c| c.name_focused)
        {
            return Some(Route::Keys);
        }
        let o = self.overlay.as_deref()?;
        if o.wardrobe_typing || o.prefs_typing || o.sheet_typing || o.panel_typing {
            Some(Route::Keys)
        } else {
            o.thread.text_focused().then_some(Route::Movie)
        }
    }

    /// The text of the field, where its window lets others read it. The
    /// keyboard never covers the field, so the player sees the others there.
    fn text(&self, window: &WindowId) -> Option<String> {
        let text = match window.as_str() {
            ids::AREAS => self
                .areas
                .as_deref()
                .filter(|p| !p.in_spawn_menu())?
                .filter(),
            ids::SPAWNER => self.enemies.as_deref()?.0.filter(),
            ids::PREFERENCES => self.preferences.as_deref()?.addons.search.as_str(),
            _ => return None,
        };
        Some(text.to_string())
    }

    fn movie(&self, act: impl FnOnce(&Overlay) -> bool) {
        if let Some(o) = self.overlay.as_deref() {
            act(o);
        }
    }

    /// Writes in the field. `strokes` goes to Bevy's fields.
    fn write(&self, stroke: Stroke, route: Route, strokes: &mut Vec<Stroke>) {
        match (route, stroke) {
            // Bevy's fields have no cursor, and the arrows could move
            // something else there.
            (Route::Keys, Stroke::Left | Stroke::Right) => {}
            (Route::Keys, stroke) => strokes.push(stroke),
            (Route::Movie, Stroke::Write(c)) => {
                self.movie(|o| type_in_field(o, c.encode_utf8(&mut [0; 4])));
            }
            (Route::Movie, Stroke::Erase) => {
                self.movie(|o| press_field_key(o, FieldKey::Backspace));
            }
            (Route::Movie, Stroke::Left) => self.movie(|o| press_field_key(o, FieldKey::Left)),
            (Route::Movie, Stroke::Right) => self.movie(|o| press_field_key(o, FieldKey::Right)),
            (Route::Movie, Stroke::Enter) => self.movie(accept_field),
        }
    }
}

/// What the player's hands do.
#[derive(bevy::ecs::system::SystemParam)]
struct Hands<'w, 's> {
    focus: Res<'w, MenuFocus>,
    pointer: Res<'w, MenuPointer>,
    mouse: Res<'w, ButtonInput<MouseButton>>,
    time: Res<'w, Time<Real>>,
    presses: MessageReader<'w, 's, MenuPress>,
    keys: Query<'w, 's, (&'static Interaction, &'static KeyCap), Changed<Interaction>>,
}

impl Hands<'_, '_> {
    /// X, as whether it went down and whether it is down.
    fn second(&self) -> (bool, bool) {
        let right = MouseButton::Right;
        let pad = self.pointer.is_pad();
        (
            pad && self.pointer.just_pressed(&self.mouse, right),
            pad && self.pointer.pressed(&self.mouse, right),
        )
    }

    /// The real mouse clicked beside the keyboard.
    fn clicked_beside(&self, window: Option<&Window>, place: Option<Rect>) -> bool {
        let clicked = !self.pointer.is_pad()
            && (self.mouse.just_pressed(MouseButton::Left)
                || self.mouse.just_pressed(MouseButton::Right));
        let at = window.and_then(Window::physical_cursor_position);
        clicked && at.zip(place).is_some_and(|(at, place)| !place.contains(at))
    }
}

/// The screen and the fonts.
#[derive(bevy::ecs::system::SystemParam)]
struct Screen<'w, 's> {
    windows: Query<'w, 's, &'static Window, With<PrimaryWindow>>,
    ui_scale: Res<'w, UiScale>,
    game: Option<Res<'w, crate::Game>>,
    font: Option<Res<'w, GameUiFont>>,
    bold: Option<Res<'w, GameUiFontBold>>,
}

impl Screen<'_, '_> {
    /// The size in the pixels of [`Val::Px`], and how many physical pixels one
    /// of them is.
    fn room(&self) -> Option<(Vec2, f32)> {
        let window = self.windows.single().ok()?;
        let pixels = window.scale_factor() * self.ui_scale.0.max(0.01);
        let size = Vec2::new(
            window.physical_width() as f32,
            window.physical_height() as f32,
        );
        (size.min_element() > 0.0).then_some((size / pixels, pixels))
    }

    fn hud_scale(&self) -> f32 {
        self.game.as_ref().map_or(1.0, |g| g.menu.hud_scale_value())
    }
}

/// Opens, runs, places and closes the keyboard.
#[allow(clippy::too_many_arguments)]
fn run(
    mut commands: Commands,
    mut keyboard: ResMut<Keyboard>,
    fields: Fields,
    mut hands: Hands,
    screen: Screen,
    mut windows: ResMut<MenuWindows>,
    mut targets: ResMut<MenuTargets>,
    mut roots: Query<&mut Node, With<Root>>,
) {
    let kb = &mut *keyboard;
    let seconds = hands.time.delta_secs().min(0.25);
    let mut pressed = Vec::new();
    for press in hands.presses.read() {
        match press.act {
            MenuAct::EditText if kb.open.is_none() => {
                let (Some(window), Some(id)) = (press.window.clone(), press.target.clone()) else {
                    continue;
                };
                let key = TargetKey { window, id };
                let rect = targets.find(&key).map(|t| t.rect).or(hands.focus.rect());
                kb.waiting = rect.map(|rect| (Field { key, rect }, 0.0));
            }
            _ if !press.is_for(KEYBOARD_ID) => {}
            MenuAct::Options { .. } => pressed.push(What::Space),
            MenuAct::Tab(-1) => pressed.push(What::Left),
            MenuAct::Tab(_) => pressed.push(What::Right),
            MenuAct::Page(-1) => pressed.push(What::Shift),
            MenuAct::Page(_) => pressed.push(What::Page),
            _ => {}
        }
    }
    let route = |field: &Field| {
        let window = &field.key.window;
        let open = windows.is_open(window.as_str());
        fields.route(window).filter(|_| open)
    };

    let has_keys = kb.waiting.as_ref().is_some_and(|w| route(&w.0).is_some());
    kb.step_waiting(has_keys, seconds);

    let mut shows = None;
    if let Some(open) = &mut kb.open {
        let route = route(&open.field);
        let stays = open.watch(route.is_some());
        let mut end = kb.end.take();
        for (state, cap) in &hands.keys {
            if *state != Interaction::Pressed {
                continue;
            }
            crate::ui_sound::request("play_gui_interface_buttonclick_small");
            if cap.0 == What::Done {
                end = end.or(Some(End::Done));
            } else {
                pressed.push(cap.0);
            }
        }
        let (just, down) = hands.second();
        if open.erase(just, down, seconds) {
            pressed.push(What::Erase);
        }
        if !hands.focus.has_pad() {
            end = Some(End::Back);
        } else if hands.clicked_beside(
            screen.windows.single().ok(),
            kb.drawn.as_ref().map(|d| d.place),
        ) {
            end = Some(End::Hide);
        }
        for what in pressed {
            if let (Some(stroke), Some(route)) = (open.press(what), route) {
                fields.write(stroke, route, &mut kb.strokes);
            }
        }
        if let (Some(end), Some(route)) = (end, route) {
            let window = &open.field.key.window;
            match finish(window, route, end) {
                Finish::Nothing => {}
                Finish::Enter => kb.strokes.push(Stroke::Enter),
                Finish::Leave => {
                    kb.leave = Some(MenuPress {
                        window: Some(window.clone()),
                        target: Some(open.field.key.id.clone()),
                        act: MenuAct::LeaveText,
                    });
                }
                Finish::AcceptMovie => fields.movie(accept_field),
                Finish::LeaveMovie => fields.movie(leave_field),
            }
        }
        if let Some(target) = targets.find(&open.field.key) {
            open.field.rect = target.rect;
        }
        if end.is_none() && stays {
            // A field that is away for a moment changes nothing.
            shows = Some(match (route, &kb.drawn) {
                (None, Some(drawn)) => drawn.cursor,
                (route, _) => route == Some(Route::Movie),
            });
        }
    }

    let (Some(cursor), Some(open), Some((room, pixels))) = (shows, &kb.open, screen.room()) else {
        kb.open = None;
        if let Some(drawn) = kb.drawn.take() {
            commands.entity(drawn.root).despawn();
            windows.close(KEYBOARD_ID);
        }
        return;
    };
    let has_line = fields.text(&open.field.key.window).is_some();
    let shape = Shape::new(room, screen.hud_scale(), has_line);
    let rect = open.field.rect;
    let field = Rect::from_corners(rect.min / pixels, rect.max / pixels);
    let at = shape.beside(field, room);
    let place = Rect::from_corners(at * pixels, (at + shape.size) * pixels);
    if let Some(drawn) = &mut kb.drawn
        && (drawn.shape, drawn.cursor) == (shape, cursor)
    {
        if drawn.place != place {
            drawn.place = place;
            if let Ok(mut node) = roots.get_mut(drawn.root) {
                (node.left, node.top) = (Val::Px(at.x), Val::Px(at.y));
            }
            windows.open(window_at(place));
        }
        return;
    }
    if let Some(old) = kb.drawn.take() {
        commands.entity(old.root).despawn();
    }
    let plain = screen.font.as_ref().and_then(|f| f.0.as_ref());
    let bold = screen.bold.as_ref().and_then(|f| f.0.as_ref()).or(plain);
    kb.drawn = Some(Drawn {
        root: draw(&mut commands, open, &shape, at, cursor, [plain, bold]),
        shape,
        cursor,
        place,
    });
    windows.open(window_at(place));
    let traits = WindowTraits {
        has_tabs: cursor,
        has_pages: true,
        ..default()
    };
    targets.set_traits(KEYBOARD_ID, traits);
}

fn window_at(place: Rect) -> OpenWindow {
    OpenWindow::new(KEYBOARD_ID)
        .layer(Layer::Keyboard)
        .rect(Some(place))
}

/// Tells the field's window that the typing ends. [`run`] reads the same kind
/// of message and cannot write it.
fn leave_text(mut keyboard: ResMut<Keyboard>, mut presses: MessageWriter<MenuPress>) {
    if keyboard.leave.is_some()
        && let Some(press) = keyboard.leave.take()
    {
        presses.write(press);
    }
}

// --- The drawing ----------------------------------------------------------

#[derive(Component)]
struct Root;

/// A key.
#[derive(Component, Debug, Clone, Copy)]
struct KeyCap(What);

/// The text on a key.
#[derive(Component)]
struct KeyLabel(What);

/// The line with the text of the field.
#[derive(Component)]
struct Line;

/// The keyboard on the screen.
struct Drawn {
    root: Entity,
    shape: Shape,
    cursor: bool,
    /// In physical pixels.
    place: Rect,
}

/// Sizes in the pixels of [`Val::Px`].
#[derive(Debug, Clone, Copy, PartialEq)]
struct Shape {
    size: Vec2,
    scale: f32,
    has_line: bool,
}

impl Shape {
    /// The distance from one key to the next.
    const STEP: Vec2 = Vec2::new(56.0, 44.0);
    /// The room between two keys.
    const GAP: f32 = 5.0;
    const PAD: f32 = 10.0;
    const LINE: f32 = 32.0;
    const TEXT: f32 = 19.0;
    /// Room for the hint bar under it.
    const BELOW: f32 = 44.0;
    const ABOVE: f32 = 8.0;
    /// The most it takes of the screen's height. Two of it fit above each
    /// other, so a field is always free of one of its two places.
    const MOST: f32 = 0.42;

    fn new(room: Vec2, hud_scale: f32, has_line: bool) -> Self {
        let line = if has_line { Self::LINE } else { 0.0 };
        let full = Vec2::new(COLUMNS, ROWS as f32) * Self::STEP - Self::GAP
            + Vec2::splat(Self::PAD * 2.0)
            + Vec2::new(0.0, line);
        // As with the hint bar, text shrinks less than a small screen does.
        let wanted = (room.y / 1080.0).clamp(0.9, 4.0) * hud_scale.clamp(0.75, 1.5);
        let scale = wanted
            .min(room.x * 0.96 / full.x)
            .min(room.y * Self::MOST / full.y);
        Self {
            size: full * scale,
            scale,
            has_line,
        }
    }

    /// The left top corner: at the bottom of the screen, or at the top if it
    /// would cover the field there.
    fn beside(&self, field: Rect, room: Vec2) -> Vec2 {
        let x = (room.x - self.size.x) * 0.5;
        let low = room.y - self.size.y - Self::BELOW * self.scale;
        let field = field.inflate(6.0 * self.scale);
        let covered = |y: f32| {
            let at = Vec2::new(x, y);
            let both = Rect::from_corners(at, at + self.size).intersect(field);
            both.width() * both.height()
        };
        let (bottom, top) = (low.max(0.0), Self::ABOVE * self.scale);
        Vec2::new(
            x,
            if covered(bottom) <= covered(top) {
                bottom
            } else {
                top
            },
        )
    }

    /// The place of a key in the keyboard.
    fn key(&self, place: &Place) -> Rect {
        let line = if self.has_line { Self::LINE } else { 0.0 };
        let corner = Vec2::new(place.x, place.row as f32) * Self::STEP
            + Vec2::new(Self::PAD, Self::PAD + line);
        let size = Vec2::new(place.wide, 1.0) * Self::STEP - Self::GAP;
        Rect::from_corners(corner * self.scale, (corner + size) * self.scale)
    }
}

fn node_at(place: Rect) -> Node {
    Node {
        position_type: PositionType::Absolute,
        left: Val::Px(place.min.x),
        top: Val::Px(place.min.y),
        width: Val::Px(place.width()),
        height: Val::Px(place.height()),
        ..default()
    }
}

/// A key as a target of the focus.
fn target(all: &[Place], place: &Place) -> MenuTarget {
    let mut target = MenuTarget::new(KEYBOARD_ID, place.id())
        .in_list("keys")
        .click(hint(place.what))
        .second("Erase")
        .options("Space")
        .own_options();
    for dir in Dir::ALL {
        target = target.neighbour(dir, Neighbour::To(beside(all, place, dir)));
    }
    // It lies in the middle of the letters.
    if matches!(place.what, What::Write('g', _)) {
        target = target.first();
    }
    target
}

fn draw(
    commands: &mut Commands,
    open: &Open,
    shape: &Shape,
    at: Vec2,
    cursor: bool,
    [plain, bold]: [Option<&Handle<Font>>; 2],
) -> Entity {
    let all = places(cursor);
    let scale = shape.scale;
    commands
        .spawn((
            Root,
            Node {
                border_radius: ui_theme::radius(ui_theme::RADIUS_LG * scale),
                ..node_at(Rect::from_corners(at, at + shape.size))
            },
            ui_theme::panel_gradient(),
            Outline::new(Val::Px(1.0), Val::ZERO, ui_theme::BORDER_ACCENT),
            FocusPolicy::Block,
            GlobalZIndex(LAYER),
        ))
        .with_children(|b| {
            if shape.has_line {
                let (bg, border) = ui_theme::input_colors(true);
                let pad = Shape::PAD * scale;
                let size = Vec2::new(shape.size.x - pad * 2.0, (Shape::LINE - 6.0) * scale);
                b.spawn((
                    Node {
                        padding: UiRect::horizontal(Val::Px(8.0 * scale)),
                        border: UiRect::all(Val::Px(1.0)),
                        border_radius: ui_theme::radius(ui_theme::RADIUS_SM),
                        align_items: AlignItems::Center,
                        overflow: Overflow::clip(),
                        ..node_at(Rect::from_corners(
                            Vec2::splat(pad),
                            Vec2::splat(pad) + size,
                        ))
                    },
                    BackgroundColor(bg),
                    BorderColor::all(border),
                ))
                .with_children(|b| {
                    b.spawn((
                        Line,
                        Text::default(),
                        ui_theme::text_font(plain, 15.0 * scale),
                        TextColor(ui_theme::TEXT_PRIMARY),
                        TextLayout::no_wrap(),
                    ));
                });
            }
            for place in &all {
                let is_word = !matches!(place.what, What::Write(..));
                let (font, size) = if is_word {
                    (plain, Shape::TEXT * 0.76)
                } else {
                    (bold, Shape::TEXT)
                };
                b.spawn((
                    Button,
                    KeyCap(place.what),
                    target(&all, place),
                    Node {
                        border: UiRect::all(Val::Px(1.0)),
                        border_radius: ui_theme::radius(ui_theme::RADIUS_SM * scale),
                        align_items: AlignItems::Center,
                        justify_content: JustifyContent::Center,
                        ..node_at(shape.key(place))
                    },
                    BackgroundColor(ui_theme::ROW_BG),
                    BorderColor::all(ui_theme::BORDER_SUBTLE),
                ))
                .with_children(|b| {
                    b.spawn((
                        KeyLabel(place.what),
                        Text::new(open.label(place.what)),
                        ui_theme::text_font(font, size * scale),
                        TextColor(ui_theme::TEXT_PRIMARY),
                        TextLayout::no_wrap(),
                    ));
                });
            }
        })
        .id()
}

/// The end of a long text, which is where the player writes.
fn line_of(text: &str) -> String {
    const MOST: usize = 44;
    let skip = text.chars().count().saturating_sub(MOST);
    let end: String = text.chars().skip(skip).collect();
    format!("{end}|")
}

/// Keeps the letters, the colours and the line up to date. The keys stay the
/// same entities, so a quick press after Shift still finds its key.
fn paint(
    keyboard: Res<Keyboard>,
    fields: Fields,
    mut caps: Query<(&KeyCap, &Interaction, &mut BackgroundColor)>,
    mut labels: Query<(&KeyLabel, &mut Text)>,
    mut lines: Query<&mut Text, (With<Line>, Without<KeyLabel>)>,
) {
    let Some(open) = &keyboard.open else { return };
    for (cap, state, mut color) in &mut caps {
        let is_on = match cap.0 {
            What::Shift => open.case != Case::Small && open.page == Page::Letters,
            What::Page => open.page == Page::Symbols,
            _ => false,
        };
        let now = match state {
            Interaction::Pressed => ui_theme::PILL_ACTIVE_BG,
            Interaction::Hovered => ui_theme::ROW_HOVER_BG,
            Interaction::None if is_on => ui_theme::ROW_SELECTED_BG,
            Interaction::None => ui_theme::ROW_BG,
        };
        color.set_if_neq(BackgroundColor(now));
    }
    for (label, mut text) in &mut labels {
        let now = open.label(label.0);
        if text.0 != now {
            text.0 = now;
        }
    }
    if let Ok(mut text) = lines.single_mut() {
        let now = line_of(&fields.text(&open.field.key.window).unwrap_or_default());
        if text.0 != now {
            text.0 = now;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::input::gamepad::{Gamepad, GamepadButton as B};
    use bevy::ui::{ComputedNode, UiGlobalTransform};

    fn field(window: &str) -> Field {
        Field {
            key: TargetKey {
                window: window.into(),
                id: "search".into(),
            },
            rect: Rect::new(100.0, 100.0, 300.0, 130.0),
        }
    }

    fn go(all: &[Place], from: &str, dir: Dir) -> String {
        let from = all.iter().find(|p| p.id().as_str() == from).unwrap();
        beside(all, from, dir).as_str().to_string()
    }

    #[test]
    fn the_dpad_reaches_every_key_and_goes_around_the_edges() {
        for cursor in [false, true] {
            let all = places(cursor);
            for row in 0..ROWS {
                let wide: f32 = all.iter().filter(|p| p.row == row).map(|p| p.wide).sum();
                assert_eq!(wide, COLUMNS, "row {row}");
            }
            let mut seen = vec![all[0].id()];
            let mut next = 0;
            while next < seen.len() {
                let from = all.iter().find(|p| p.id() == seen[next]).unwrap();
                next += 1;
                for dir in Dir::ALL {
                    let to = beside(&all, from, dir);
                    if !seen.contains(&to) {
                        seen.push(to);
                    }
                }
            }
            assert_eq!(seen.len(), all.len());
        }
        let all = places(false);
        assert_eq!(go(&all, "key/1-0", Dir::Left), "key/1-9");
        assert_eq!(go(&all, "key/1-9", Dir::Right), "key/1-0");
        assert_eq!(go(&all, "key/1-4", Dir::Down), "key/2-4");
        // Space lies under the middle letters, and Done under the last ones.
        assert_eq!(go(&all, "key/3-4", Dir::Down), "key/4-2");
        assert_eq!(go(&all, "key/3-9", Dir::Down), "key/4-4");
        assert_eq!(go(&all, "key/0-9", Dir::Up), "key/4-4");
        assert_eq!(go(&all, "key/4-0", Dir::Down), "key/0-0");
        assert_eq!(go(&all, "key/4-4", Dir::Right), "key/4-0");
    }

    #[test]
    fn both_pages_fill_every_key_once() {
        for page in [LETTERS, SYMBOLS] {
            let all: String = page.concat();
            assert!(page.iter().all(|row| row.chars().count() == 10));
            for c in all.chars() {
                assert_eq!(all.matches(c).count(), 1, "{c}");
                assert!(!matches!(code_of(c), KeyCode::Unidentified(_)), "{c}");
            }
        }
    }

    #[test]
    fn shift_makes_one_capital_and_twice_keeps_them() {
        let mut open = Open::new(field("sheet"));
        let a = What::Write('a', '$');
        let write = |open: &mut Open, what| match open.press(what) {
            Some(Stroke::Write(c)) => c,
            other => panic!("{other:?}"),
        };
        assert_eq!(write(&mut open, a), 'a');
        open.press(What::Shift);
        assert_eq!(open.label(a), "A");
        // A digit does not use it up.
        assert_eq!(write(&mut open, What::Write('1', '1')), '1');
        assert_eq!(write(&mut open, a), 'A');
        assert_eq!(write(&mut open, a), 'a');
        open.press(What::Shift);
        open.press(What::Shift);
        assert_eq!((write(&mut open, a), write(&mut open, a)), ('A', 'A'));
        open.press(What::Shift);
        assert_eq!(write(&mut open, a), 'a');
        // The other page has no capitals, and Shift leads back from it.
        open.press(What::Page);
        assert_eq!(write(&mut open, a), '$');
        open.press(What::Shift);
        assert_eq!((open.page, write(&mut open, a)), (Page::Letters, 'A'));
    }

    #[test]
    fn a_stroke_is_a_press_and_a_release_like_a_real_keys() {
        let [down, up] = Stroke::Write('B').messages(Entity::PLACEHOLDER);
        assert_eq!((down.key_code, up.key_code), (KeyCode::KeyB, KeyCode::KeyB));
        assert_eq!(down.logical_key, Key::Character("B".into()));
        assert_eq!(down.text.as_deref(), Some("B"));
        assert_eq!(down.state, ButtonState::Pressed);
        assert_eq!((up.state, up.text), (ButtonState::Released, None));
        // The creator knows the space by its key and the others by its text.
        let [space, _] = Stroke::Write(' ').messages(Entity::PLACEHOLDER);
        assert_eq!(space.logical_key, Key::Space);
        assert_eq!(space.text.as_deref(), Some(" "));
        // These write nothing in a field that only looks at the text.
        for (stroke, code) in [
            (Stroke::Erase, KeyCode::Backspace),
            (Stroke::Enter, KeyCode::Enter),
        ] {
            let [down, _] = stroke.messages(Entity::PLACEHOLDER);
            assert_eq!((down.key_code, down.text), (code, None));
        }
    }

    #[test]
    fn done_keeps_a_name_and_b_does_not() {
        let end = |window: &str, route, end| finish(&window.into(), route, end);
        use Route::{Keys, Movie};
        assert_eq!(end("sheet", Keys, End::Done), Finish::Enter);
        assert_eq!(end("sheet", Keys, End::Back), Finish::Leave);
        assert_eq!(end("Mail", Movie, End::Done), Finish::AcceptMovie);
        assert_eq!(end("Mail", Movie, End::Back), Finish::LeaveMovie);
        // Enter would delete the character.
        assert_eq!(end(ids::DIALOG, Movie, End::Done), Finish::LeaveMovie);
        // Enter would open the area or spawn the enemy.
        for window in [ids::AREAS, ids::SPAWNER] {
            assert_eq!(end(window, Keys, End::Done), Finish::Nothing);
            assert_eq!(end(window, Keys, End::Back), Finish::Nothing);
        }
        assert_eq!(end("sheet", Keys, End::Hide), Finish::Nothing);
    }

    #[test]
    fn it_waits_for_the_field_and_goes_with_it() {
        let mut kb = Keyboard {
            waiting: Some((field("Mail"), 0.0)),
            ..default()
        };
        kb.step_waiting(false, 0.1);
        assert!(kb.open.is_none() && kb.waiting.is_some());
        kb.step_waiting(true, 0.1);
        assert!(kb.waiting.is_none());
        let open = kb.open.as_mut().unwrap();
        for _ in 0..PATIENCE {
            assert!(open.watch(false));
        }
        assert!(open.watch(true));
        for _ in 0..PATIENCE {
            assert!(open.watch(false));
        }
        assert!(!open.watch(false));

        // A field that never takes the keys opens nothing.
        let mut kb = Keyboard {
            waiting: Some((field("Mail"), 0.0)),
            ..default()
        };
        for _ in 0..10 {
            kb.step_waiting(false, 0.1);
        }
        assert!(kb.open.is_none() && kb.waiting.is_none());
    }

    #[test]
    fn holding_x_erases_more() {
        let mut open = Open::new(field("sheet"));
        assert!(open.erase(true, true, 0.01));
        let count = (0..100).filter(|_| open.erase(false, true, 0.01)).count();
        assert!((6..=9).contains(&count), "{count}");
        assert!(!open.erase(false, false, 0.01));
        assert!(!open.erase(false, true, 1.0), "it was let go");
    }

    #[test]
    fn it_fits_a_small_screen_and_leaves_the_field_free() {
        for room in [Vec2::new(1280.0, 800.0), Vec2::new(1920.0, 1080.0)] {
            for hud_scale in [0.5, 1.0, 1.5] {
                for has_line in [false, true] {
                    let shape = Shape::new(room, hud_scale, has_line);
                    let inside = Rect::from_corners(Vec2::ZERO, shape.size);
                    for place in places(true) {
                        let key = shape.key(&place);
                        assert!(inside.contains(key.min) && inside.contains(key.max));
                    }
                    for y in 0..(room.y as usize - 40) {
                        let corner = Vec2::new(room.x * 0.5 - 100.0, y as f32);
                        let field = Rect::from_corners(corner, corner + Vec2::new(200.0, 32.0));
                        let at = shape.beside(field, room);
                        let place = Rect::from_corners(at, at + shape.size);
                        assert!(place.min.min_element() >= 0.0);
                        assert!(place.max.x <= room.x && place.max.y <= room.y);
                        assert!(place.intersect(field).is_empty(), "{room} {y}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_long_text_shows_its_end() {
        assert_eq!(line_of("dxun"), "dxun|");
        let long = "a".repeat(60) + "z";
        let shown = line_of(&long);
        assert!(shown.ends_with("az|") && shown.chars().count() == 45);
    }

    /// The menus with one window that has a text field, and a gamepad.
    struct Menus {
        app: App,
        pad: Entity,
        window: &'static str,
    }

    #[derive(Resource, Default)]
    struct Heard(Vec<(KeyCode, Option<String>)>, Vec<MenuAct>);

    fn hear(
        mut keys: MessageReader<KeyboardInput>,
        mut presses: MessageReader<MenuPress>,
        mut heard: ResMut<Heard>,
    ) {
        let down = keys.read().filter(|k| k.state == ButtonState::Pressed);
        heard
            .0
            .extend(down.map(|k| (k.key_code, k.text.as_ref().map(ToString::to_string))));
        heard.1.extend(presses.read().map(|p| p.act));
    }

    impl Menus {
        fn new(window: &'static str) -> Self {
            let mut app = App::new();
            app.init_resource::<ButtonInput<MouseButton>>()
                .init_resource::<bevy::input::mouse::AccumulatedMouseMotion>()
                .init_resource::<bevy::input::mouse::AccumulatedMouseScroll>()
                .init_resource::<UiScale>()
                .init_resource::<Time<Real>>()
                .init_resource::<Heard>()
                .insert_resource(crate::ccs_ui::CcsUiState {
                    name_focused: true,
                    ..default()
                })
                .add_plugins(super::super::MenuFocusPlugin)
                .add_systems(Update, hear);
            // The plugin may be a part of the menu focus already.
            if !app.is_plugin_added::<KeyboardPlugin>() {
                app.add_plugins(KeyboardPlugin);
            }
            app.world_mut().spawn((Window::default(), PrimaryWindow));
            let pad = app.world_mut().spawn(Gamepad::default()).id();
            let target = MenuTarget::new(window, "name").click("Type").text();
            let part = super::super::Reported {
                target,
                rect: Rect::new(100.0, 100.0, 300.0, 130.0),
                clip: None,
            };
            let world = app.world_mut();
            world
                .resource_mut::<MenuWindows>()
                .open(OpenWindow::new(window));
            world
                .resource_mut::<MenuTargets>()
                .report(window, vec![part]);
            let mut menus = Self { app, pad, window };
            // The first press only shows the focus.
            menus.tap(B::South);
            menus
        }

        fn frame(&mut self, down: &[B], up: &[B]) {
            let world = self.app.world_mut();
            let mut pad = world.get_mut::<Gamepad>(self.pad).unwrap();
            let buttons = pad.digital_mut();
            buttons.clear();
            down.iter().for_each(|b| buttons.press(*b));
            up.iter().for_each(|b| buttons.release(*b));
            self.app.update();
            self.lay_out();
        }

        /// Stands in for Bevy's layout.
        fn lay_out(&mut self) {
            let px = |v: Val| match v {
                Val::Px(px) => px,
                other => panic!("{other:?}"),
            };
            let world = self.app.world_mut();
            let mut roots = world.query_filtered::<&Node, With<Root>>();
            let Some(root) = roots.iter(world).next() else {
                return;
            };
            let from = Vec2::new(px(root.left), px(root.top));
            let mut keys = world.query_filtered::<(
                &Node,
                &mut ComputedNode,
                &mut UiGlobalTransform,
                &mut InheritedVisibility,
            ), With<KeyCap>>();
            for (node, mut computed, mut at, mut seen) in keys.iter_mut(world) {
                let size = Vec2::new(px(node.width), px(node.height));
                let corner = from + Vec2::new(px(node.left), px(node.top));
                computed.size = size;
                *at = UiGlobalTransform::from_translation(corner + size * 0.5);
                *seen = InheritedVisibility::VISIBLE;
            }
        }

        fn tap(&mut self, button: B) {
            self.frame(&[button], &[]);
            self.frame(&[], &[button]);
            self.frame(&[], &[]);
        }

        fn is_open(&self) -> bool {
            self.app.world().resource::<Keyboard>().open.is_some()
        }

        fn at(&self) -> String {
            let focus = self.app.world().resource::<MenuFocus>();
            let target = focus.target().unwrap();
            format!("{} {}", target.window.as_str(), target.id.as_str())
        }

        /// The text of the pressed keys, with the names of those without one.
        fn typed(&mut self) -> String {
            let heard = std::mem::take(&mut self.app.world_mut().resource_mut::<Heard>().0);
            let text = |(code, text): (KeyCode, Option<String>)| {
                text.unwrap_or_else(|| format!("<{code:?}>"))
            };
            heard.into_iter().map(text).collect()
        }

        fn heard(&self, act: MenuAct) -> bool {
            self.app.world().resource::<Heard>().1.contains(&act)
        }
    }

    #[test]
    fn a_gamepad_writes_a_name() {
        let mut menus = Menus::new(ids::CHARACTER_CREATOR);
        assert!(!menus.is_open());
        menus.tap(B::South);
        assert!(menus.is_open());
        assert_eq!(menus.at(), format!("{KEYBOARD_ID} key/2-4"));
        menus.tap(B::LeftTrigger2);
        menus.tap(B::South);
        menus.tap(B::DPadRight);
        menus.tap(B::South);
        menus.tap(B::North);
        menus.tap(B::West);
        assert_eq!(menus.typed(), "Gh <Backspace>");
        // Bevy's fields have no cursor, so the bumpers do nothing.
        menus.tap(B::LeftTrigger);
        assert_eq!(menus.typed(), "");
        menus.tap(B::RightTrigger2);
        menus.tap(B::South);
        assert_eq!(menus.typed(), "/");

        menus.tap(B::Start);
        assert!(!menus.is_open());
        assert_eq!(menus.typed(), "<Enter>");
        // Start closed only the keyboard, and the focus is back.
        assert!(!menus.heard(MenuAct::Close));
        assert_eq!(menus.at(), format!("{} name", menus.window));
    }

    #[test]
    fn b_closes_only_the_keyboard() {
        let mut menus = Menus::new(ids::SPAWNER);
        menus.tap(B::South);
        assert!(menus.is_open());
        menus.tap(B::East);
        assert!(!menus.is_open());
        assert_eq!(menus.typed(), "", "Enter would spawn the enemy");
        assert!(!menus.heard(MenuAct::Close));
        assert_eq!(menus.at(), format!("{} name", ids::SPAWNER));
        menus.tap(B::East);
        assert!(menus.heard(MenuAct::Close), "the window is next");
    }

    #[test]
    fn it_closes_when_its_field_goes_away() {
        let mut menus = Menus::new(ids::CHARACTER_CREATOR);
        menus.tap(B::South);
        assert!(menus.is_open());
        let mut state = menus
            .app
            .world_mut()
            .resource_mut::<crate::ccs_ui::CcsUiState>();
        state.name_focused = false;
        for _ in 0..=PATIENCE {
            menus.frame(&[], &[]);
        }
        assert!(!menus.is_open());
        menus.frame(&[], &[]);
        let windows = menus.app.world().resource::<MenuWindows>();
        assert!(!windows.is_open(KEYBOARD_ID));

        // The same when the whole window closes.
        let mut menus = Menus::new(ids::SPAWNER);
        menus.tap(B::South);
        assert!(menus.is_open());
        let mut windows = menus.app.world_mut().resource_mut::<MenuWindows>();
        windows.close(ids::SPAWNER);
        for _ in 0..=PATIENCE + 1 {
            menus.frame(&[], &[]);
        }
        assert!(!menus.is_open());
        assert_eq!(menus.typed(), "");
    }
}
