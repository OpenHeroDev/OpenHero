//! The window that asks a player once how the game should look and which
//! combat style they want.
//!
//! It opens over character select as soon as that has loaded, also for players
//! who have a `gameplay.txt` from before the window existed. A card only marks
//! an answer. The Continue button sets the optional effects ([`LookPreset`])
//! and the combat style, and saves both at once, together with a line that says
//! the question has been answered. Without an answer nothing is written, and the
//! window comes back at the next start.
//!
//! A new player chooses between two looks. A player who already has settings
//! can also keep those, and their own combat style is marked at the start. The
//! Escape key and B on a gamepad then close the window and change nothing. They
//! do nothing for a new player, because the question comes only once and should
//! not go away by accident.
//!
//! While the window is open, character select gets neither the mouse nor the
//! keys. `preferences_ui::covers_select` asks [`is_open`] for that, and
//! [`take_keys`] takes the pressed keys away from every shortcut. The window
//! waits while Preferences or the Load Game window is open there. Preferences
//! holds a copy of all settings, so an answer given meanwhile would be lost.
//!
//! Runs that no player watches never ask ([`runs_alone`]).

use std::sync::atomic::{AtomicBool, Ordering};

use bevy::input::InputSystems;
use bevy::prelude::*;
use bevy::ui::{FocusPolicy, UiSystems};
use bevy::window::PrimaryWindow;
use input::options::{CombatStyle, LookPreset};

use crate::Game;
use crate::flash::retail_ui::{
    self as retail, HEADING, Look, PointerState, RetailControl, SIZE_HEADING, SIZE_TITLE, Style,
    TEXT, TEXT_BRIGHT, widgets,
};
use crate::flash::ui_theme;
use crate::flash::{GameUiFont, GameUiFontBold, Overlay};
use crate::menu_focus::{
    Closer, Dir, Layer, MenuAct, MenuPress, MenuTarget, MenuWindows, Neighbour, OpenWindow,
};

/// The window's name for the menu focus.
const ID: &str = "openhero_look_choice";

/// Above every window, and below the free pointer and the loading screen.
const Z: i32 = 40;

/// The panel's width, and the most height it needs, on a stage that is 1080
/// pixels high with the HUD at 100%.
const DESIGN: Vec2 = Vec2::new(940.0, 790.0);
/// From the edge of a card to the strip with its name, and from there to what is
/// in the strip.
const CARD_SIDE: f32 = 4.0;
const TITLE_SIDE: f32 = 8.0;

/// How long character select has to be ready before the window opens, in
/// seconds. The movie draws its list in that time.
const SETTLE: f32 = 0.5;

static OPEN: AtomicBool = AtomicBool::new(false);

/// Whether the window is open. It then has the mouse and the keys to itself.
pub(crate) fn is_open() -> bool {
    OPEN.load(Ordering::Relaxed)
}

/// Settings of a run that nobody sits at. Some of them never reach character
/// select, but a run can also log out to it.
const ALONE: [&str; 13] = [
    "OPENHERO_SHOT",
    "OPENHERO_SHOT_KEYS",
    "OPENHERO_STORY_SHOTS",
    "OPENHERO_CHARSELECT_SHOT",
    "OPENHERO_CHARSELECT_SCRIPT",
    "OPENHERO_CCS_SCRIPT",
    "OPENHERO_LOGOUT_AFTER",
    "OPENHERO_CONTROL_SOCKET",
    "OPENHERO_CONSOLE",
    "OPENHERO_CMDS",
    "OPENHERO_SCRIPT",
    "OPENHERO_DEMO",
    "OPENHERO_PICKER_CHOOSE",
];

/// Whether this run is a test, a demo or a run that a program controls.
fn runs_alone(
    setting: impl Fn(&str) -> Option<String>,
    mut args: impl Iterator<Item = String>,
) -> bool {
    let on = |value: String| !matches!(value.trim(), "" | "0");
    ALONE.iter().any(|key| setting(key).is_some_and(on))
        || args.any(|a| {
            ["--cmds", "--script", "--demo"].contains(&a.as_str())
                || a.starts_with("--control-socket")
        })
}

pub(crate) struct LookChoicePlugin;

impl Plugin for LookChoicePlugin {
    fn build(&self, app: &mut App) {
        if runs_alone(|key| viewer::run_env::var(key).ok(), std::env::args()) {
            return;
        }
        app.init_resource::<LookWindow>()
            .add_systems(
                PreUpdate,
                take_keys.after(InputSystems).before(UiSystems::Focus),
            )
            .add_systems(Update, run.after(crate::flash::FlashSet));
    }
}

/// The look a player can choose.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Choice {
    #[default]
    Retail,
    Enhanced,
    /// Only for a player who already has settings.
    Keep,
}

/// The combat styles in the order of their cards.
const STYLES: [CombatStyle; 3] = [
    CombatStyle::Classic,
    CombatStyle::Tactical,
    CombatStyle::Action,
];

/// One part of the window that can be pressed.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Look(Choice),
    Style(CombatStyle),
    /// The button that confirms both answers.
    Continue,
}

impl Default for Part {
    fn default() -> Self {
        Self::Look(Choice::default())
    }
}

impl Part {
    /// The parts from top to bottom, as they are drawn.
    fn rows(existing: bool) -> Vec<Vec<Part>> {
        let mut rows = vec![vec![
            Self::Look(Choice::Retail),
            Self::Look(Choice::Enhanced),
        ]];
        if existing {
            rows.push(vec![Self::Look(Choice::Keep)]);
        }
        rows.push(STYLES.map(Self::Style).to_vec());
        rows.push(vec![Self::Continue]);
        rows
    }

    fn all(existing: bool) -> Vec<Part> {
        Self::rows(existing).concat()
    }

    /// Where the focus starts. It is on the look that is marked then.
    fn first(existing: bool) -> Self {
        Self::Look(Choice::first(existing))
    }

    fn name(self) -> &'static str {
        match self {
            Self::Look(Choice::Retail) => "retail",
            Self::Look(Choice::Enhanced) => "enhanced",
            Self::Look(Choice::Keep) => "keep",
            Self::Style(CombatStyle::Classic) => "classic",
            Self::Style(CombatStyle::Tactical) => "tactical",
            Self::Style(CombatStyle::Action) => "action",
            Self::Continue => "continue",
        }
    }

    /// The part next to this one, for the arrow keys and the D-pad.
    fn next(self, dir: Dir, existing: bool) -> Option<Self> {
        let rows = Self::rows(existing);
        let (y, x) = rows.iter().enumerate().find_map(|(y, row)| {
            let x = row.iter().position(|part| *part == self)?;
            Some((y, x))
        })?;
        match dir {
            Dir::Left => rows[y].get(x.checked_sub(1)?).copied(),
            Dir::Right => rows[y].get(x + 1).copied(),
            Dir::Up | Dir::Down => {
                let to = if dir == Dir::Up {
                    rows.get(y.checked_sub(1)?)?
                } else {
                    rows.get(y + 1)?
                };
                let (from, last) = (rows[y].len() - 1, to.len() - 1);
                // The ends of a row lead to the ends of the other row.
                let at = if from == 0 { last / 2 } else { x * last / from };
                to.get(at).copied()
            }
        }
    }

    /// The part for the menu focus.
    fn target(self, existing: bool) -> MenuTarget {
        let label = if self == Self::Continue {
            "Continue"
        } else {
            "Select"
        };
        let mut target = MenuTarget::new(ID, self.name()).click(label);
        if self == Self::first(existing) {
            target = target.first();
        }
        for dir in Dir::ALL {
            let to = self
                .next(dir, existing)
                .map_or(Neighbour::Stop, |to| Neighbour::To(to.name().into()));
            target = target.neighbour(dir, to);
        }
        target
    }
}

impl Choice {
    /// The look that is marked at the start.
    fn first(existing: bool) -> Self {
        if existing { Self::Keep } else { Self::Retail }
    }
}

/// Both answers together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Answer {
    look: Choice,
    style: CombatStyle,
}

/// Sets what the answer stands for and saves it. The files are written before
/// this returns, so closing the game right after loses nothing.
fn answer(game: &mut Game, answer: Answer) {
    let gameplay = &mut game.menu.gameplay;
    match answer.look {
        Choice::Retail => gameplay.apply_look_preset(LookPreset::Retail),
        Choice::Enhanced => gameplay.apply_look_preset(LookPreset::Enhanced),
        Choice::Keep => {}
    }
    gameplay.look_answered();
    crate::config::save_gameplay(game);
    // The switch loads the style's own controls, so it is left out where
    // nothing changes.
    if game.style != answer.style {
        crate::set_style(game, answer.style, true);
    }
}

/// What a key does in the window.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Key {
    Move(Dir),
    /// Tab goes through the parts in order, and Shift+Tab back.
    Step(i32),
    Choose,
    Back,
}

fn key_of(keys: &ButtonInput<KeyCode>) -> Option<Key> {
    use KeyCode as K;
    let shift = keys.any_pressed([K::ShiftLeft, K::ShiftRight]);
    [
        (K::Escape, Key::Back),
        (K::Enter, Key::Choose),
        (K::NumpadEnter, Key::Choose),
        (K::Space, Key::Choose),
        (K::ArrowLeft, Key::Move(Dir::Left)),
        (K::ArrowRight, Key::Move(Dir::Right)),
        (K::ArrowUp, Key::Move(Dir::Up)),
        (K::ArrowDown, Key::Move(Dir::Down)),
        (K::Tab, Key::Step(if shift { -1 } else { 1 })),
    ]
    .into_iter()
    .find(|(code, _)| keys.just_pressed(*code))
    .map(|(_, key)| key)
}

#[derive(Resource, Default)]
struct LookWindow {
    root: Option<Entity>,
    /// The player had a settings file when the window opened.
    existing: bool,
    /// The answers that are marked.
    marked: Answer,
    /// The combat style when the window opened.
    style_before: CombatStyle,
    /// The part that Enter presses. It follows the mouse and the gamepad.
    at: Part,
    key: Option<Key>,
    /// How long character select has been ready, in seconds.
    ready_for: f32,
    /// The scale, the fonts and the answers that the window was drawn with.
    drawn: Option<(u32, bool, bool, Answer)>,
}

impl LookWindow {
    fn start(&mut self, existing: bool, style: CombatStyle) {
        self.existing = existing;
        self.marked = Answer {
            look: Choice::first(existing),
            style,
        };
        self.style_before = style;
        self.at = Part::first(existing);
        self.key = None;
    }

    /// Marks an answer, or gives both when the player confirms them.
    fn choose(&mut self, part: Part) -> Option<Answer> {
        self.at = part;
        match part {
            Part::Look(look) => self.marked.look = look,
            Part::Style(style) => self.marked.style = style,
            Part::Continue => return Some(self.marked),
        }
        None
    }

    /// What a key press leads to.
    fn press(&mut self, key: Key) -> Option<Answer> {
        match key {
            Key::Move(dir) => {
                if let Some(next) = self.at.next(dir, self.existing) {
                    self.at = next;
                }
                None
            }
            Key::Step(by) => {
                let all = Part::all(self.existing);
                let at = all.iter().position(|part| *part == self.at).unwrap_or(0);
                let to = (at as i32 + by).rem_euclid(all.len() as i32);
                self.at = all[to as usize];
                None
            }
            Key::Choose => self.choose(self.at),
            Key::Back => self.existing.then_some(Answer {
                look: Choice::Keep,
                style: self.style_before,
            }),
        }
    }
}

/// Takes the keys that were pressed, so that no shortcut of the game sees
/// them. Alt+Enter still changes the window mode. Keys stay down for the rest
/// of the game, so none of them counts as pressed again after the window has
/// closed.
fn take_keys(mut keys: ResMut<ButtonInput<KeyCode>>, mut state: ResMut<LookWindow>) {
    if state.root.is_none() || keys.get_just_pressed().next().is_none() {
        return;
    }
    let alt = keys.any_pressed([KeyCode::AltLeft, KeyCode::AltRight]);
    if alt && keys.just_pressed(KeyCode::Enter) {
        return;
    }
    state.key = key_of(&keys).or(state.key);
    let pressed: Vec<KeyCode> = keys.get_just_pressed().copied().collect();
    for key in pressed {
        keys.clear_just_pressed(key);
    }
}

/// Marks a piece of SWTOR's art that lights up while this part has the focus.
/// The mouse, the keys and a gamepad all move the focus.
#[derive(Component)]
struct Lit(Part);

/// What a piece of this part shows.
fn pointer_of(part: Part, at: Part) -> Option<PointerState> {
    Some(if part == at {
        PointerState::Over
    } else {
        PointerState::Up
    })
}

#[derive(bevy::ecs::system::SystemParam)]
struct Screen<'w, 's> {
    loading: Query<'w, 's, (), With<crate::LoadingScreen>>,
    load: Option<Res<'w, crate::AreaLoad>>,
    windows: Query<'w, 's, &'static Window, With<PrimaryWindow>>,
    ui_scale: Res<'w, UiScale>,
    font: Option<Res<'w, GameUiFont>>,
    bold: Option<Res<'w, GameUiFontBold>>,
}

impl Screen<'_, '_> {
    /// Whether character select shows, with nothing of OpenHero's over it.
    fn is_free(&self, overlay: &Overlay, game: &Game) -> bool {
        crate::charselect::active()
            && self.load.is_none()
            && self.loading.is_empty()
            && overlay.shown
            && overlay.thread.status().ready
            && !game.flash_prefs_open
            && !overlay
                .windows
                .is_open(crate::flash::custom_menus::LOAD_GAME_ID)
    }
}

/// How large the window is drawn, in the interface's own units. `stage` is
/// the size of the game's window in logical pixels.
fn scale_of(stage: Vec2, hud_scale: f32, ui_scale: f32) -> f32 {
    let wanted = hud_scale.clamp(0.5, 1.5) * (stage.y / 1080.0).clamp(1.0, 2.5);
    let room = (stage - Vec2::splat(24.0)).max(Vec2::ONE) / DESIGN;
    wanted.min(room.x).min(room.y).max(0.1) / ui_scale.max(0.1)
}

#[allow(clippy::too_many_arguments)]
fn run(
    mut commands: Commands,
    mut game: ResMut<Game>,
    overlay: Option<Res<Overlay>>,
    screen: Screen,
    time: Res<Time<Real>>,
    parts: Query<(&Interaction, &Part), Changed<Interaction>>,
    mut lights: Query<(&Lit, &mut RetailControl)>,
    mut presses: MessageReader<MenuPress>,
    mut menus: ResMut<MenuWindows>,
    mut state: ResMut<LookWindow>,
) {
    let state = &mut *state;
    let closes = presses
        .read()
        .filter(|p| p.is_for(ID) && p.act == MenuAct::Close)
        .count()
        > 0;
    let free = game.menu.gameplay.asks_for_look()
        && overlay.is_some_and(|overlay| screen.is_free(&overlay, &game));
    let (true, Ok(window)) = (free, screen.windows.single()) else {
        state.ready_for = 0.0;
        close(&mut commands, &mut menus, state);
        return;
    };
    if state.root.is_none() {
        state.ready_for += time.delta_secs().min(0.1);
        if state.ready_for < SETTLE {
            return;
        }
        let existing = crate::config::gameplay_path().is_some_and(|p| p.exists());
        state.start(existing, game.style);
    } else {
        let before = state.marked;
        let mut chosen = state.key.take().and_then(|key| state.press(key));
        if closes {
            chosen = chosen.or(state.press(Key::Back));
        }
        for (interaction, part) in &parts {
            match interaction {
                Interaction::Pressed => chosen = chosen.or(state.choose(*part)),
                Interaction::Hovered => state.at = *part,
                Interaction::None => {}
            }
        }
        if chosen.is_some() || state.marked != before {
            crate::ui_sound::request("play_gui_interface_buttonclick");
        }
        if let Some(chosen) = chosen {
            answer(&mut game, chosen);
            close(&mut commands, &mut menus, state);
            return;
        }
    }

    // B does nothing for a new player.
    let closer = if state.existing {
        Closer::Window
    } else {
        Closer::Never
    };
    let whole = Vec2::new(
        window.physical_width() as f32,
        window.physical_height() as f32,
    );
    menus.open(
        OpenWindow::question(ID)
            .closer(closer)
            .rect(Some(Rect::from_corners(Vec2::ZERO, whole))),
    );
    // A question of the movie that came up later is below this window too.
    if menus
        .top()
        .is_some_and(|w| w.layer == Layer::Question && w.id != ID)
    {
        menus.raise(ID);
    }

    let stage = Vec2::new(window.width(), window.height());
    let scale = scale_of(stage, game.menu.hud_scale_value(), screen.ui_scale.0);
    let font = screen.font.as_deref().and_then(|f| f.0.as_ref());
    let bold = screen.bold.as_deref().and_then(|f| f.0.as_ref());
    let look = Some((
        scale.to_bits(),
        font.is_some(),
        bold.is_some(),
        state.marked,
    ));
    if state.root.is_none() || state.drawn != look {
        if let Some(old) = state.root.take() {
            commands.entity(old).try_despawn();
        }
        let sheet = Sheet {
            style: Style::new(scale, font.cloned(), bold.or(font).cloned()),
            existing: state.existing,
            marked: state.marked,
            at: state.at,
        };
        state.root = Some(sheet.draw(&mut commands));
        state.drawn = look;
        OPEN.store(true, Ordering::Relaxed);
    }
    for (lit, mut control) in &mut lights {
        let pointer = pointer_of(lit.0, state.at);
        if control.pointer != pointer {
            control.pointer = pointer;
        }
    }
}

fn close(commands: &mut Commands, menus: &mut MenuWindows, state: &mut LookWindow) {
    let Some(root) = state.root.take() else {
        return;
    };
    commands.entity(root).try_despawn();
    menus.close(ID);
    (state.drawn, state.key, state.ready_for) = (None, None, 0.0);
    OPEN.store(false, Ordering::Relaxed);
}

fn is_marked(part: Part, marked: Answer) -> bool {
    match part {
        Part::Look(look) => look == marked.look,
        Part::Style(style) => style == marked.style,
        Part::Continue => false,
    }
}

const TITLE: &str = "CHOOSE HOW YOU WANT TO PLAY";
const EFFECTS_TITLE: &str = "Visual Effects";
const COMBAT_TITLE: &str = "Combat Style";
const LATER: &str = "You can change the combat style and each of the effects later on the Addons tab in Preferences.";

const RETAIL: &str = "The game looks as it does in SWTOR, except that lightsaber blades and blaster bolts are round.";
const ENHANCED: &str =
    "The game shows all of the effects in this list. They can lower your frame rate.";

/// The effects of the two looks, and whether Retail has them. Enhanced has
/// them all.
const EFFECTS: [(&str, bool); 8] = [
    ("Round lightsaber blades and blaster bolts", true),
    ("Grass that bends and that lightsabers can cut", false),
    ("Foam along the edge of the water", false),
    ("More effect lights, and lights on blaster bolts", false),
    ("Burn marks from lightsabers and blasters", false),
    ("A fan of light behind fast lightsaber swings", false),
    ("Bodies that jolt when a blaster bolt hits them", false),
    ("Lightsaber kills that cut enemies apart", false),
];

/// What a combat style's card says.
fn about_style(style: CombatStyle) -> &'static str {
    match style {
        CombatStyle::Classic => {
            "Combat works as it does in SWTOR. You choose a target and use abilities from your quickbars."
        }
        CombatStyle::Tactical => {
            "SWTOR's combat with a pause. You can stop the fight and line up as many as six actions."
        }
        CombatStyle::Action => {
            "The camera follows your aim. The enemy at your crosshair is your target."
        }
    }
}

/// The size of the explanations. It is a little under SWTOR's 14, so that the
/// whole window fits a small screen.
const SIZE_ABOUT: f32 = 13.0;

/// What the window is drawn from.
struct Sheet {
    style: Style,
    existing: bool,
    marked: Answer,
    at: Part,
}

impl Sheet {
    fn px(&self, v: f32) -> Val {
        self.style.px(v)
    }

    /// A text that goes on in the next line where it has to.
    fn text(&self, text: &str, size: f32, colour: Color) -> (Text, TextFont, TextColor) {
        let Style { scale, font, .. } = &self.style;
        (
            Text::new(text),
            ui_theme::text_font(font.as_ref(), size * scale),
            TextColor(colour),
        )
    }

    fn draw(&self, commands: &mut Commands) -> Entity {
        // The dark sheet covers the screen and stops the mouse.
        let mut root = commands.spawn((
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.6)),
            FocusPolicy::Block,
            GlobalZIndex(Z),
        ));
        root.with_children(|root| {
            let node = Node {
                width: self.px(DESIGN.x),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                row_gap: self.px(10.0),
                // The title stands in the bar of the frame. Inside of the
                // frame's rim, the margin is 10 on every side.
                padding: UiRect {
                    left: self.px(20.0),
                    top: self.px(49.0),
                    right: self.px(19.0),
                    bottom: self.px(22.5),
                },
                ..default()
            };
            let frame = retail::Part::FrameDialog;
            widgets::panel(root, &self.style, node, frame, Look::Normal)
                .with_children(|panel| self.inside(panel));
        });
        root.id()
    }

    fn inside(&self, panel: &mut ChildSpawnerCommands) {
        let title = Node {
            position_type: PositionType::Absolute,
            left: self.px(12.0),
            top: self.px(13.0),
            ..default()
        };
        // The bar of this frame is low, and so is its title.
        let low = Style {
            scale: self.style.scale * SIZE_HEADING / SIZE_TITLE,
            ..self.style.clone()
        };
        widgets::title(panel, &low, title, TITLE);

        self.section(panel, EFFECTS_TITLE);
        panel.spawn(self.row()).with_children(|cards| {
            self.look(cards, Choice::Retail, "Retail", RETAIL);
            self.look(cards, Choice::Enhanced, "Enhanced", ENHANCED);
        });
        if self.existing {
            panel.spawn(self.row()).with_children(|row| {
                self.card(row, Part::Look(Choice::Keep), |card| {
                    self.title(card, Part::Look(Choice::Keep), "Keep my current effects");
                });
            });
        }
        self.section(panel, COMBAT_TITLE);
        panel.spawn(self.row()).with_children(|cards| {
            for style in STYLES {
                let part = Part::Style(style);
                self.card(cards, part, |card| {
                    self.title(card, part, style.name());
                    card.spawn(self.about()).with_children(|about| {
                        about.spawn(self.text(about_style(style), SIZE_ABOUT, TEXT));
                    });
                });
            }
        });
        self.confirm(panel);
        panel.spawn((
            self.text(LATER, SIZE_ABOUT, TEXT),
            TextLayout::justify(Justify::Center),
        ));
    }

    /// The heading over a row of cards.
    fn section(&self, panel: &mut ChildSpawnerCommands, text: &str) {
        let node = Node {
            width: Val::Percent(100.0),
            height: self.px(28.0),
            flex_shrink: 0.0,
            ..default()
        };
        widgets::header(panel, &self.style, node, text);
    }

    fn row(&self) -> Node {
        Node {
            width: Val::Percent(100.0),
            column_gap: self.px(14.0),
            align_items: AlignItems::Stretch,
            ..default()
        }
    }

    /// A card that is a button as a whole. All cards of a row are equally
    /// wide, whatever they say.
    fn card(
        &self,
        row: &mut ChildSpawnerCommands,
        part: Part,
        inside: impl FnOnce(&mut ChildSpawnerCommands),
    ) {
        let node = Node {
            flex_basis: Val::Px(0.0),
            flex_grow: 1.0,
            min_width: Val::Px(0.0),
            flex_direction: FlexDirection::Column,
            row_gap: self.px(6.0),
            padding: UiRect::axes(self.px(CARD_SIDE), self.px(8.0)),
            ..default()
        };
        let frame = retail::Part::ContentFrame;
        let mut card = widgets::panel(row, &self.style, node, frame, Look::Normal);
        card.insert((Button, part, part.target(self.existing)));
        card.with_children(inside);
    }

    /// A card's name, and whether it is the marked one. SWTOR's panel has one
    /// picture for all states. So the radio button shows which answer is
    /// marked, and the strip of the lists in Preferences shows the focus.
    fn title(&self, card: &mut ChildSpawnerCommands, part: Part, name: &str) {
        let marked = is_marked(part, self.marked);
        let pointer = pointer_of(part, self.at);
        let node = Node {
            width: Val::Percent(100.0),
            height: self.px(30.0),
            padding: UiRect::horizontal(self.px(TITLE_SIDE)),
            column_gap: self.px(8.0),
            align_items: AlignItems::Center,
            flex_shrink: 0.0,
            ..default()
        };
        let strip = retail::Part::ListRow;
        let state = RetailControl {
            pointer,
            ..default()
        };
        let mut line = widgets::list_row(card, &self.style, node, strip, "", state);
        line.insert((Lit(part), BackgroundColor(Color::NONE)));
        line.with_children(|line| {
            let radio = retail::Part::Radio;
            let size = radio.natural_size();
            line.spawn((
                Lit(part),
                Node {
                    width: self.px(size.x),
                    height: self.px(size.y),
                    flex_shrink: 0.0,
                    ..default()
                },
                self.style.part(radio),
                RetailControl {
                    selected: marked,
                    pointer,
                    ..default()
                },
                BackgroundColor(if marked {
                    ui_theme::BORDER_GOLD
                } else {
                    ui_theme::INPUT_BG
                }),
            ));
            let colour = if marked { HEADING } else { TEXT_BRIGHT };
            let node = Node {
                flex_grow: 1.0,
                ..default()
            };
            line.spawn((node, self.text(name, SIZE_HEADING, colour)));
            if marked {
                line.spawn(self.text("Selected", SIZE_ABOUT, HEADING));
            }
        });
    }

    /// What stands under a card's name. It begins where the radio button does.
    fn about(&self) -> Node {
        Node {
            width: Val::Percent(100.0),
            flex_direction: FlexDirection::Column,
            padding: UiRect::horizontal(self.px(TITLE_SIDE)),
            ..default()
        }
    }

    fn look(&self, cards: &mut ChildSpawnerCommands, choice: Choice, name: &str, about: &str) {
        let part = Part::Look(choice);
        self.card(cards, part, |card| {
            self.title(card, part, name);
            card.spawn(self.about()).with_children(|card| {
                card.spawn(self.text(about, SIZE_ABOUT, TEXT));
            });
            card.spawn(Node {
                row_gap: self.px(3.0),
                ..self.about()
            })
            .with_children(|list| {
                for (effect, in_retail) in EFFECTS {
                    self.effect(list, effect, in_retail || choice == Choice::Enhanced);
                }
            });
        });
    }

    /// One line of a card's list.
    fn effect(&self, list: &mut ChildSpawnerCommands, name: &str, on: bool) {
        let (word, tone, colour) = if on {
            ("On", retail::CAN_PAY, TEXT)
        } else {
            let weak = TEXT.with_alpha(0.6);
            ("Off", weak, weak)
        };
        list.spawn(Node {
            column_gap: self.px(8.0),
            ..default()
        })
        .with_children(|row| {
            row.spawn(Node {
                width: self.px(28.0),
                flex_shrink: 0.0,
                ..default()
            })
            .with_children(|mark| {
                mark.spawn(self.text(word, SIZE_ABOUT, tone));
            });
            row.spawn(Node {
                flex_basis: Val::Px(0.0),
                flex_grow: 1.0,
                min_width: Val::Px(0.0),
                ..default()
            })
            .with_children(|label| {
                label.spawn(self.text(name, SIZE_ABOUT, colour));
            });
        });
    }

    fn confirm(&self, to: &mut ChildSpawnerCommands) {
        let node = Node {
            width: self.px(200.0),
            height: self.px(36.0),
            flex_shrink: 0.0,
            ..default()
        };
        let part = Part::Continue;
        // The keys light it as well, so it does not follow the mouse by itself.
        let state = RetailControl {
            pointer: pointer_of(part, self.at),
            ..default()
        };
        let gold = retail::Part::ButtonGold;
        widgets::button(to, &self.style, node, gold, "Continue", state).insert((
            Button,
            part,
            Lit(part),
            part.target(self.existing),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flash::window_frame::pad_tests::{assert_all_reached, laid_out};
    use crate::menu_focus::TargetId;

    /// Runs a test with a settings folder of its own.
    fn with_settings(tag: &str, test: impl FnOnce(&std::path::Path)) {
        let _guard = crate::flash::LIVE_STATE_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let dir =
            std::env::temp_dir().join(format!("openhero_look_choice_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let before = std::env::var_os("OPENHERO_SETTINGS");
        // SAFETY: every test that moves the settings folder holds the lock.
        unsafe { std::env::set_var("OPENHERO_SETTINGS", &dir) };
        test(&dir);
        match before {
            Some(v) => unsafe { std::env::set_var("OPENHERO_SETTINGS", v) },
            None => unsafe { std::env::remove_var("OPENHERO_SETTINGS") },
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_answer_is_in_the_file_at_once_and_stays() {
        with_settings("answer", |dir| {
            for (choice, extras) in [(Choice::Enhanced, true), (Choice::Retail, false)] {
                let _ = std::fs::remove_file(dir.join("gameplay.txt"));
                let mut game = crate::config::new_game(false);
                assert!(game.menu.gameplay.asks_for_look());
                let style = game.style;
                answer(
                    &mut game,
                    Answer {
                        look: choice,
                        style,
                    },
                );
                // The game is closed here, and starts again.
                let next = crate::config::load_gameplay();
                assert!(!next.asks_for_look());
                assert!(next.round_bolts && next.graphics.round_sabers);
                assert_eq!(next.graphics.cuttable_grass, extras);
                assert_eq!(next.graphics.dismemberment, extras);
                // A later save, as when a character is made, keeps it.
                crate::config::save_gameplay(&mut game);
                assert_eq!(crate::config::load_gameplay(), next);
            }
        });
    }

    #[test]
    fn keeping_the_settings_changes_only_the_answer() {
        with_settings("keep", |dir| {
            let old = "round_sabers 0\nround_bolts 0\nbending_grass 1\nsaber_marks 0\n";
            std::fs::write(dir.join("gameplay.txt"), old).unwrap();
            let mut game = crate::config::new_game(false);
            let before = game.menu.gameplay;
            assert!(before.asks_for_look());
            let mut state = window(true);
            state.start(true, game.style);
            let kept = state.press(Key::Back).unwrap();
            answer(&mut game, kept);
            assert!(!dir.join("style.txt").exists());
            let mut after = crate::config::load_gameplay();
            assert!(!after.asks_for_look());
            after.look_choice = before.look_choice;
            assert_eq!(after, before);
        });
    }

    #[test]
    fn the_combat_style_is_switched_and_saved_with_the_look() {
        with_settings("style", |_| {
            for style in STYLES {
                let mut game = crate::config::new_game(false);
                let look = Choice::Enhanced;
                answer(&mut game, Answer { look, style });
                assert_eq!((game.style, game.menu.style), (style, style));
                assert_eq!(CombatStyle::saved(), style);
                let saved = crate::config::load_gameplay();
                assert!(!saved.asks_for_look() && saved.bolt_jolts);
            }
        });
    }

    #[test]
    fn every_combat_style_has_a_card() {
        assert!(CombatStyle::ALL.iter().all(|s| STYLES.contains(s)));
        assert_eq!(STYLES.len(), CombatStyle::ALL.len());
    }

    fn window(existing: bool) -> LookWindow {
        let mut state = LookWindow::default();
        state.start(existing, CombatStyle::Tactical);
        state
    }

    #[test]
    fn escape_changes_nothing() {
        for existing in [true, false] {
            let mut state = window(existing);
            state.choose(Part::Look(Choice::Enhanced));
            state.choose(Part::Style(CombatStyle::Action));
            let kept = Answer {
                look: Choice::Keep,
                style: CombatStyle::Tactical,
            };
            assert_eq!(state.press(Key::Back), existing.then_some(kept));
        }
    }

    #[test]
    fn a_card_marks_an_answer_and_continue_gives_both() {
        for existing in [true, false] {
            let mut state = window(existing);
            // The marked answers at the start are what the player has now.
            let first = Answer {
                look: Choice::first(existing),
                style: CombatStyle::Tactical,
            };
            assert_eq!(state.choose(Part::Continue), Some(first));
            state.at = Part::Look(Choice::Enhanced);
            assert_eq!(state.press(Key::Choose), None);
            state.at = Part::Style(CombatStyle::Action);
            assert_eq!(state.press(Key::Choose), None);
            state.at = Part::Continue;
            let both = Answer {
                look: Choice::Enhanced,
                style: CombatStyle::Action,
            };
            assert_eq!(state.press(Key::Choose), Some(both));
        }
    }

    #[test]
    fn the_keys_reach_every_part() {
        for existing in [false, true] {
            let all = Part::all(existing);
            // Tab goes round, and Shift+Tab goes back.
            let mut state = window(existing);
            let start = state.at;
            let mut seen = vec![];
            for _ in &all {
                seen.push(state.at);
                assert_eq!(state.press(Key::Step(1)), None);
            }
            assert_eq!(state.at, start);
            assert!(all.iter().all(|part| seen.contains(part)));
            state.press(Key::Step(-1));
            assert_eq!(Some(&state.at), seen.last());
            // Moving marks nothing.
            assert_eq!(state.marked.look, Choice::first(existing));

            // So do the arrows, from any part to any other.
            for from in &all {
                let mut found = vec![*from];
                let mut at = 0;
                while at < found.len() {
                    for dir in Dir::ALL {
                        if let Some(next) = found[at].next(dir, existing)
                            && !found.contains(&next)
                        {
                            found.push(next);
                        }
                    }
                    at += 1;
                }
                assert_eq!(found.len(), all.len(), "{from:?}");
            }
        }
    }

    #[test]
    fn up_and_down_keep_to_their_side() {
        let retail = Part::Look(Choice::Retail);
        let enhanced = Part::Look(Choice::Enhanced);
        let (classic, action) = (
            Part::Style(CombatStyle::Classic),
            Part::Style(CombatStyle::Action),
        );
        assert_eq!(retail.next(Dir::Down, false), Some(classic));
        assert_eq!(enhanced.next(Dir::Down, false), Some(action));
        assert_eq!(action.next(Dir::Up, false), Some(enhanced));
        assert_eq!(classic.next(Dir::Down, false), Some(Part::Continue));
        assert_eq!(Part::Continue.next(Dir::Down, false), None);
        assert_eq!(retail.next(Dir::Left, false), None);
    }

    #[test]
    fn the_window_takes_the_keys_from_the_shortcuts() {
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<LookWindow>()
            .add_systems(Update, take_keys);
        let press = |app: &mut App, key| {
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keys.clear();
            keys.press(key);
            app.update();
            let keys = app.world().resource::<ButtonInput<KeyCode>>();
            assert!(keys.pressed(key));
            keys.just_pressed(key)
        };
        assert!(press(&mut app, KeyCode::F10), "the window is closed");
        let root = app.world_mut().spawn_empty().id();
        app.world_mut().resource_mut::<LookWindow>().root = Some(root);
        assert!(!press(&mut app, KeyCode::KeyC));
        assert_eq!(app.world().resource::<LookWindow>().key, None);
        assert!(!press(&mut app, KeyCode::Escape));
        let key = app.world().resource::<LookWindow>().key;
        assert_eq!(key, Some(Key::Back));
        // Alt+Enter is the window mode's.
        press(&mut app, KeyCode::AltLeft);
        assert!(press(&mut app, KeyCode::Enter));
    }

    #[test]
    fn the_drawn_window_fits_a_steam_deck_and_the_dpad_reaches_every_part() {
        let deck = Vec2::new(1280.0, 800.0);
        for existing in [false, true] {
            let state = window(existing);
            let parts = laid_out(deck.as_uvec2(), |commands| {
                let sheet = Sheet {
                    style: Style::new(scale_of(deck, 1.0, 1.0), None, None),
                    existing,
                    marked: state.marked,
                    at: state.at,
                };
                sheet.draw(commands);
            });
            assert_eq!(parts.len(), Part::all(existing).len());
            // The panel's padding and its last line stand around the parts.
            let screen = Rect::from_corners(Vec2::ZERO, deck).inflate(-20.0);
            for part in &parts {
                let (at, id) = (part.rect, &part.target.key.id);
                assert!(
                    screen.contains(at.min) && screen.contains(at.max),
                    "{id:?}: {at:?}"
                );
            }
            let start = assert_all_reached("the question", ID, &parts);
            assert_eq!(start, Some(TargetId::from(Part::first(existing).name())));
        }
    }

    #[test]
    fn the_marked_cards_and_the_focus_look_different() {
        use crate::flash::retail_ui::RetailPart;
        use crate::flash::window_frame::pad_tests::drawn;

        let mut state = window(true);
        state.choose(Part::Look(Choice::Enhanced));
        state.at = Part::Continue;
        let mut app = drawn(UVec2::new(1280, 800), |commands| {
            let sheet = Sheet {
                style: Style::new(0.9, None, None),
                existing: true,
                marked: state.marked,
                at: state.at,
            };
            sheet.draw(commands);
        });
        let world = app.world_mut();
        let mut marked = Vec::new();
        let mut lit = Vec::new();
        let mut pieces = world.query::<(&Lit, &RetailPart, &RetailControl)>();
        for (piece, art, control) in pieces.iter(world) {
            if control.selected {
                assert_eq!(art.part, retail::Part::Radio);
                marked.push(piece.0);
            }
            if control.pointer == Some(PointerState::Over) {
                lit.push(piece.0);
            }
        }
        assert_eq!(marked.len(), 2);
        assert!(marked.contains(&Part::Look(Choice::Enhanced)));
        assert!(marked.contains(&Part::Style(CombatStyle::Tactical)));
        assert_eq!(lit, [Part::Continue]);
    }

    #[test]
    fn it_fits_a_steam_deck_and_follows_the_hud_scale() {
        let deck = Vec2::new(1280.0, 800.0);
        for hud in [0.5, 1.0, 1.5] {
            let size = DESIGN * scale_of(deck, hud, 1.0);
            assert!(size.x <= 1256.1 && size.y <= 776.1, "{hud}: {size}");
        }
        let large = Vec2::new(2560.0, 1440.0);
        assert!(scale_of(large, 0.8, 1.0) < scale_of(large, 1.0, 1.0));
        assert!(scale_of(large, 1.0, 1.0) > scale_of(deck, 1.0, 1.0));
        // The interface's own scale is taken out again.
        let twice = scale_of(large, 1.0, 2.0) * 2.0;
        assert!((twice - scale_of(large, 1.0, 1.0)).abs() < 1e-4);
    }

    #[test]
    fn runs_without_a_player_never_ask() {
        let none = || std::iter::empty::<String>();
        assert!(!runs_alone(|_| None, none()));
        for key in ALONE {
            let set = |value: &'static str| move |k: &str| (k == key).then(|| value.to_string());
            assert!(runs_alone(set("1"), none()), "{key}");
            assert!(!runs_alone(set("0"), none()), "{key}");
            assert!(!runs_alone(set(""), none()), "{key}");
        }
        let args = |a: &str| [a.to_string()].into_iter();
        for alone in ["--cmds", "--script", "--demo", "--control-socket"] {
            assert!(runs_alone(|_| None, args(alone)), "{alone}");
        }
        assert!(!runs_alone(|_| None, args("--area")));
    }
}
