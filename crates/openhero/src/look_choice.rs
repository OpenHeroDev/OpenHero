//! The window that asks a player once how the game should look.
//!
//! It opens over character select as soon as that has loaded, also for players
//! who have a `gameplay.txt` from before the window existed. The answer sets
//! the optional effects ([`LookPreset`]) and is saved at once, together with a
//! line that says the question has been answered. Without an answer nothing is
//! written, and the window comes back at the next start.
//!
//! A new player chooses between two looks. A player who already has settings
//! can also keep those. The Escape key and B on a gamepad do the same as
//! "Keep my current settings". They do nothing for a new player, because the
//! question comes only once and should not go away by accident.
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
use input::options::LookPreset;

use crate::Game;
use crate::flash::ui_theme::{self, ButtonKind};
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
const DESIGN: Vec2 = Vec2::new(900.0, 640.0);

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

/// One answer. It is also the component of the answer's button.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Choice {
    #[default]
    Retail,
    Enhanced,
    /// Only for a player who already has settings.
    Keep,
}

impl Choice {
    fn all(existing: bool) -> &'static [Choice] {
        let all = &[Choice::Retail, Choice::Enhanced, Choice::Keep];
        if existing { all } else { &all[..2] }
    }

    /// Where the focus starts.
    fn first(existing: bool) -> Self {
        if existing { Self::Keep } else { Self::Retail }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Retail => "retail",
            Self::Enhanced => "enhanced",
            Self::Keep => "keep",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Retail => "Use Retail",
            Self::Enhanced => "Use Enhanced",
            Self::Keep => "Keep my current settings",
        }
    }

    /// The answer next to this one, for the arrow keys and the D-pad.
    fn next(self, dir: Dir, existing: bool) -> Option<Self> {
        match (self, dir) {
            (Self::Retail, Dir::Right) => Some(Self::Enhanced),
            (Self::Enhanced, Dir::Left) | (Self::Keep, Dir::Up) => Some(Self::Retail),
            (Self::Retail | Self::Enhanced, Dir::Down) if existing => Some(Self::Keep),
            _ => None,
        }
    }

    /// The button for the menu focus.
    fn target(self, existing: bool) -> MenuTarget {
        let mut target = MenuTarget::new(ID, self.name()).click("Choose");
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

/// Sets what the answer stands for and saves it. The file is written before
/// this returns, so closing the game right after loses nothing.
fn answer(game: &mut Game, choice: Choice) {
    let gameplay = &mut game.menu.gameplay;
    match choice {
        Choice::Retail => gameplay.apply_look_preset(LookPreset::Retail),
        Choice::Enhanced => gameplay.apply_look_preset(LookPreset::Enhanced),
        Choice::Keep => {}
    }
    gameplay.look_answered();
    crate::config::save_gameplay(game);
}

/// What a key does in the window.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Key {
    Move(Dir),
    /// Tab goes through the answers in order, and Shift+Tab back.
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
    /// The answer that Enter chooses. It follows the mouse and the gamepad.
    selected: Choice,
    key: Option<Key>,
    /// How long character select has been ready, in seconds.
    ready_for: f32,
    /// The scale and the fonts that the window was drawn with.
    drawn: Option<(u32, bool, bool)>,
}

impl LookWindow {
    /// What a key press leads to.
    fn press(&mut self, key: Key) -> Option<Choice> {
        match key {
            Key::Move(dir) => {
                if let Some(next) = self.selected.next(dir, self.existing) {
                    self.selected = next;
                }
                None
            }
            Key::Step(by) => {
                let all = Choice::all(self.existing);
                let at = all.iter().position(|c| *c == self.selected).unwrap_or(0);
                let to = (at as i32 + by).rem_euclid(all.len() as i32);
                self.selected = all[to as usize];
                None
            }
            Key::Choose => Some(self.selected),
            Key::Back => self.existing.then_some(Choice::Keep),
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

/// Marks a card or a button whose edge shows the selected answer.
#[derive(Component)]
struct Edge(Choice);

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
    buttons: Query<(&Interaction, &Choice), Changed<Interaction>>,
    mut edges: Query<(&Edge, &mut BorderColor)>,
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
        state.existing = crate::config::gameplay_path().is_some_and(|p| p.exists());
        state.selected = Choice::first(state.existing);
        state.key = None;
    } else {
        let mut chosen = state.key.take().and_then(|key| state.press(key));
        if closes {
            chosen = chosen.or(state.press(Key::Back));
        }
        for (interaction, choice) in &buttons {
            match interaction {
                Interaction::Pressed => chosen = Some(*choice),
                Interaction::Hovered => state.selected = *choice,
                Interaction::None => {}
            }
        }
        if let Some(choice) = chosen {
            crate::ui_sound::request("play_gui_interface_buttonclick");
            answer(&mut game, choice);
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
    let look = Some((scale.to_bits(), font.is_some(), bold.is_some()));
    if state.root.is_none() || state.drawn != look {
        if let Some(old) = state.root.take() {
            commands.entity(old).try_despawn();
        }
        let sheet = Sheet {
            scale,
            font,
            bold: bold.or(font),
            existing: state.existing,
            selected: state.selected,
        };
        state.root = Some(sheet.draw(&mut commands));
        state.drawn = look;
        OPEN.store(true, Ordering::Relaxed);
    }
    for (edge, mut colour) in &mut edges {
        colour.set_if_neq(edge_colour(edge.0 == state.selected));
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

fn edge_colour(selected: bool) -> BorderColor {
    BorderColor::all(if selected {
        ui_theme::BORDER_HOVER
    } else {
        ui_theme::BORDER_PANEL
    })
}

const TITLE: &str = "Choose Your Visual Effects";
const INTRO: &str = "OpenHero can look like SWTOR, or it can add effects that SWTOR does not have.";
const LATER: &str = "This choice changes only the effects in the lists. You can change each of them later in Preferences, on the Lightsaber Effects, Visual Effects and Combat pages of the Addons tab.";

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

/// What the window is drawn from.
struct Sheet<'a> {
    scale: f32,
    font: Option<&'a Handle<Font>>,
    bold: Option<&'a Handle<Font>>,
    existing: bool,
    selected: Choice,
}

impl Sheet<'_> {
    fn px(&self, v: f32) -> Val {
        Val::Px(v * self.scale)
    }

    fn text(&self, text: &str, size: f32, colour: Color) -> (Text, TextFont, TextColor) {
        (
            Text::new(text),
            ui_theme::text_font(self.font, size * self.scale),
            TextColor(colour),
        )
    }

    fn heading(&self, text: &str, size: f32, colour: Color) -> (Text, TextFont, TextColor) {
        (
            Text::new(text),
            ui_theme::text_font(self.bold, size * self.scale),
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
            root.spawn((
                Node {
                    width: self.px(DESIGN.x),
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Center,
                    row_gap: self.px(12.0),
                    padding: UiRect::all(self.px(20.0)),
                    border: UiRect::all(Val::Px(1.0)),
                    border_radius: ui_theme::radius(ui_theme::RADIUS_LG),
                    ..default()
                },
                BackgroundColor(ui_theme::PANEL_BG),
                ui_theme::panel_gradient(),
                BorderColor::all(ui_theme::BORDER_PANEL),
                ui_theme::card_shadow(),
            ))
            .with_children(|panel| {
                panel.spawn(self.heading(TITLE, 24.0, ui_theme::TEXT_HEADER_GOLD));
                panel.spawn(self.text(INTRO, 14.0, ui_theme::TEXT_PRIMARY));
                panel.spawn(ui_theme::accent_divider_node(ui_theme::BORDER_ACCENT));
                panel
                    .spawn(Node {
                        width: Val::Percent(100.0),
                        column_gap: self.px(16.0),
                        align_items: AlignItems::Stretch,
                        ..default()
                    })
                    .with_children(|cards| {
                        self.card(cards, Choice::Retail, "Retail", RETAIL);
                        self.card(cards, Choice::Enhanced, "Enhanced", ENHANCED);
                    });
                if self.existing {
                    self.button(panel, Choice::Keep, ButtonKind::Secondary);
                }
                panel.spawn((
                    self.text(LATER, 13.0, ui_theme::TEXT_MUTED),
                    TextLayout::justify(Justify::Center),
                ));
            });
        });
        root.id()
    }

    fn card(&self, cards: &mut ChildSpawnerCommands, choice: Choice, name: &str, about: &str) {
        cards
            .spawn((
                Edge(choice),
                Node {
                    // Both cards are equally wide, whatever they say.
                    flex_basis: Val::Px(0.0),
                    flex_grow: 1.0,
                    min_width: Val::Px(0.0),
                    flex_direction: FlexDirection::Column,
                    row_gap: self.px(10.0),
                    padding: UiRect::all(self.px(16.0)),
                    border: UiRect::all(Val::Px(1.0)),
                    border_radius: ui_theme::radius(ui_theme::RADIUS_MD),
                    ..default()
                },
                BackgroundColor(ui_theme::CARD_BG),
                ui_theme::card_gradient(),
                edge_colour(choice == self.selected),
            ))
            .with_children(|card| {
                card.spawn(self.heading(name, 20.0, ui_theme::TEXT_HEADER_CYAN));
                card.spawn(self.text(about, 14.0, ui_theme::TEXT_PRIMARY));
                card.spawn(Node {
                    flex_direction: FlexDirection::Column,
                    flex_grow: 1.0,
                    row_gap: self.px(5.0),
                    ..default()
                })
                .with_children(|list| {
                    for (effect, in_retail) in EFFECTS {
                        self.effect(list, effect, in_retail || choice == Choice::Enhanced);
                    }
                });
                self.button(card, choice, ButtonKind::Primary);
            });
    }

    /// One line of a card's list.
    fn effect(&self, list: &mut ChildSpawnerCommands, name: &str, on: bool) {
        let (word, tone, colour) = if on {
            ("On", ui_theme::TEXT_SUCCESS, ui_theme::TEXT_PRIMARY)
        } else {
            ("Off", ui_theme::TEXT_MUTED, ui_theme::TEXT_MUTED)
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
                mark.spawn(self.heading(word, 13.0, tone));
            });
            row.spawn(Node {
                flex_basis: Val::Px(0.0),
                flex_grow: 1.0,
                min_width: Val::Px(0.0),
                ..default()
            })
            .with_children(|label| {
                label.spawn(self.text(name, 13.0, colour));
            });
        });
    }

    fn button(&self, to: &mut ChildSpawnerCommands, choice: Choice, kind: ButtonKind) {
        let (background, _, tone) = ui_theme::button_colors(kind, true);
        // The third answer is the smaller one.
        let (height, size) = if choice == Choice::Keep {
            (30.0, 13.0)
        } else {
            (36.0, 15.0)
        };
        to.spawn((
            Button,
            choice,
            Edge(choice),
            choice.target(self.existing),
            Node {
                height: self.px(height),
                flex_shrink: 0.0,
                padding: UiRect::horizontal(self.px(18.0)),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                border: UiRect::all(Val::Px(1.0)),
                border_radius: ui_theme::radius(ui_theme::RADIUS_SM),
                ..default()
            },
            BackgroundColor(background),
            ui_theme::button_gradient(kind),
            edge_colour(choice == self.selected),
        ))
        .with_children(|button| {
            button.spawn(self.heading(choice.label(), size, tone));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::menu_focus::{MenuFocus, MenuFocusPlugin, MenuTargets, Reported};
    use bevy::input::gamepad::{Gamepad, GamepadButton};
    use bevy::input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll};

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
                answer(&mut game, choice);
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
            answer(&mut game, Choice::Keep);
            let mut after = crate::config::load_gameplay();
            assert!(!after.asks_for_look());
            after.look_choice = before.look_choice;
            assert_eq!(after, before);
        });
    }

    fn window(existing: bool) -> LookWindow {
        LookWindow {
            existing,
            selected: Choice::first(existing),
            ..default()
        }
    }

    #[test]
    fn escape_keeps_the_settings_or_does_nothing() {
        assert_eq!(window(true).press(Key::Back), Some(Choice::Keep));
        assert_eq!(window(false).press(Key::Back), None);
        assert_eq!(window(true).press(Key::Choose), Some(Choice::Keep));
        assert_eq!(window(false).press(Key::Choose), Some(Choice::Retail));
    }

    #[test]
    fn the_keys_reach_every_answer() {
        for existing in [false, true] {
            let all = Choice::all(existing);
            // Tab goes round, and Shift+Tab goes back.
            let mut state = window(existing);
            let start = state.selected;
            let mut seen = vec![];
            for _ in all {
                seen.push(state.selected);
                assert_eq!(state.press(Key::Step(1)), None);
            }
            assert_eq!(state.selected, start);
            assert!(all.iter().all(|c| seen.contains(c)));
            state.press(Key::Step(-1));
            assert_eq!(Some(&state.selected), seen.last());

            // So do the arrows, from any answer to any other.
            for from in all {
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
                assert!(found.iter().all(|c| all.contains(c)));
            }
        }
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

    /// The menus with this window open and its buttons where they are drawn.
    fn menus(existing: bool) -> (App, Entity) {
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<AccumulatedMouseMotion>()
            .init_resource::<AccumulatedMouseScroll>()
            .init_resource::<Time<Real>>()
            .add_plugins(MenuFocusPlugin);
        app.world_mut().spawn((Window::default(), PrimaryWindow));
        let pad = app.world_mut().spawn(Gamepad::default()).id();
        let world = app.world_mut();
        world
            .resource_mut::<MenuWindows>()
            .open(OpenWindow::question(ID));
        let parts = Choice::all(existing).iter().map(|choice| {
            let middle = match choice {
                Choice::Retail => Vec2::new(430.0, 520.0),
                Choice::Enhanced => Vec2::new(850.0, 520.0),
                Choice::Keep => Vec2::new(640.0, 580.0),
            };
            Reported {
                target: choice.target(existing),
                rect: Rect::from_center_size(middle, Vec2::new(200.0, 30.0)),
                clip: None,
            }
        });
        world
            .resource_mut::<MenuTargets>()
            .report(ID, parts.collect());
        (app, pad)
    }

    /// Presses a button of the gamepad, lets it go, and names the focus.
    fn tap(app: &mut App, pad: Entity, button: GamepadButton) -> String {
        for down in [true, false] {
            let mut pad = app.world_mut().get_mut::<Gamepad>(pad).unwrap();
            let buttons = pad.digital_mut();
            buttons.clear();
            if down {
                buttons.press(button);
            } else {
                buttons.release(button);
            }
            app.update();
        }
        let focus = app.world().resource::<MenuFocus>();
        assert!(focus.is_shown());
        focus.target().unwrap().id.as_str().to_string()
    }

    #[test]
    fn the_dpad_reaches_every_answer() {
        use GamepadButton as B;
        // The first press only shows where the focus is.
        let (mut app, pad) = menus(false);
        assert_eq!(tap(&mut app, pad, B::DPadRight), "retail");
        assert_eq!(tap(&mut app, pad, B::DPadRight), "enhanced");
        assert_eq!(tap(&mut app, pad, B::DPadDown), "enhanced");
        assert_eq!(tap(&mut app, pad, B::DPadLeft), "retail");

        let (mut app, pad) = menus(true);
        assert_eq!(tap(&mut app, pad, B::DPadUp), "keep");
        assert_eq!(tap(&mut app, pad, B::DPadUp), "retail");
        assert_eq!(tap(&mut app, pad, B::DPadRight), "enhanced");
        assert_eq!(tap(&mut app, pad, B::DPadDown), "keep");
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
