//! The ring of windows. Holding Start opens it, and it opens one of eight
//! windows. It is the ability wheel's drawing with names in place of icons.
//!
//! # Choosing
//!
//! The D-pad and the right stick light an entry. The eight entries stand where
//! the eight directions of the D-pad point. Letting go of Start opens the lit
//! one. If none is lit then, the ring stays, and A opens what is lit. B closes
//! the ring.
//!
//! The left stick moves the character and never chooses. The ability wheel has
//! the same rule, and the gamepad's left stick stays with the game while any
//! window is open. The D-pad is under the same thumb, so a player can hold
//! Start with one hand and choose with the other.
//!
//! # The order in a frame
//!
//! [`run`] is in `PreUpdate`, before [`MenuFocusSet::Read`].
//!
//! 1. `read_input` puts `Action::WindowRing` into `Game::frame.pressed` in
//!    `Update`. [`run`] takes it out at the start of the next frame.
//! 2. It reports the ring to [`MenuWindows`], so the menus have the gamepad
//!    from that same frame on.
//! 3. The choice goes into `Game::frame.pressed` as the window's own action.
//!    `flash::input::pointer` runs after [`MenuFocusSet::Read`] and takes it
//!    out in the same frame, as it does with a bound key. The windows thus
//!    have one path to open and close.
//!
//! The menus never saw Start go down, or have already counted it as held.
//! Its release is therefore no tap, and the Escape menu stays closed. The game
//! ignores the button until it was let go.

use bevy::input::InputSystems;
use bevy::input::gamepad::Gamepad;
use bevy::input::mouse::AccumulatedMouseMotion;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use input::Action;
use play::wheel::Wheel;

use super::device::{MenuPad, Role};
use super::nav::Dir;
use super::windows::Closing;
use super::{
    Layer, MenuAct, MenuDevice, MenuFocus, MenuFocusSet, MenuFocusSettings, MenuPress, MenuTargets,
    MenuWindows, OpenWindow, WindowTraits, ids,
};
use crate::flash::ability_wheel::{self, Dots, Picture};
use crate::flash::{GameUiFont, GameUiFontBold, Overlay, game_windows, sheet_ui};

/// The ring's name among the windows.
pub(crate) const RING_ID: &str = "openhero_window_ring";

/// How much larger it is than the ability wheel, because names need more room
/// than icons.
const SCALE: f32 = 1.6;

/// How long the windows may take to close before a new one opens in their
/// place, in seconds.
const PATIENCE: f32 = 1.0;

/// How far from the middle a press of the D-pad puts the pointer, as a part of
/// the wheel's unit. It is where the entries stand.
const DPAD_REACH: f32 = 0.15;

/// The entries, clockwise from the top. The last part is the name the open
/// window has in [`MenuWindows`].
const ENTRIES: [(Action, &str, &str); 8] = [
    (Action::CharacterSheet, "Character", sheet_ui::CHARACTER_ID),
    (Action::Inventory, "Inventory", sheet_ui::INVENTORY_ID),
    (Action::Abilities, "Abilities", game_windows::ABILITIES_ID),
    (Action::MissionLog, "Mission Log", ids::MISSION_LOG),
    (Action::Map, "Map", ids::MAP),
    (Action::Companions, "Companions", "AllianceWindow"),
    (Action::Mail, "Mail", "Mail"),
    (Action::Preferences, "Preferences", ids::PREFERENCES),
];

/// What the player's hands do in one frame.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Hands {
    /// The button that opened the ring is down.
    held: bool,
    /// The direction of the whole D-pad, y down, in a frame in which one of
    /// its directions went down.
    dpad: Option<Vec2>,
    /// The right stick, up positive.
    stick: Vec2,
    /// The mouse's motion in parts of the screen's height, while the mouse is
    /// in use.
    motion: Vec2,
    accept: bool,
    /// The player uses the gamepad.
    pad: bool,
    seconds: f32,
}

/// How the ring ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Choose(usize),
    Close,
}

#[derive(Resource, Default)]
pub(super) struct WindowRing {
    wheel: Wheel,
    /// The button that opened it has not been let go yet.
    held: bool,
    /// A choice that waits until the windows that are in its way have closed,
    /// and for how long already.
    waiting: Option<(Action, f32)>,
}

impl WindowRing {
    pub(super) fn is_open(&self) -> bool {
        self.wheel.open
    }

    fn open(&mut self) {
        self.wheel
            .set_entries(vec![ENTRIES.len()], vec![0; ENTRIES.len()]);
        self.wheel.open();
        self.held = true;
        self.waiting = None;
    }

    fn close(&mut self) {
        self.wheel.cancel();
        self.held = false;
    }

    /// Works out one frame of the open ring.
    fn step(&mut self, hands: &Hands) -> Option<End> {
        if let Some(to) = hands.dpad.and_then(Vec2::try_normalize) {
            // The pointer stays there until something else moves it.
            let [x, y] = self.wheel.pointer;
            let by = to * DPAD_REACH - Vec2::new(x, y);
            self.wheel.point(by.x, by.y);
        }
        self.wheel.point(hands.motion.x, hands.motion.y);
        self.wheel.stick(hands.stick.x, -hands.stick.y);
        if self.held {
            // A stick that is let go lights nothing, as in the ability wheel.
            // After Start came up it keeps the entry, because A comes next.
            self.wheel.tick(hands.seconds);
        }
        let lit = self.wheel.lit;
        if hands.accept
            && let Some(entry) = lit
        {
            return Some(End::Choose(entry));
        }
        if self.held && !hands.held {
            self.held = false;
            return match lit {
                Some(entry) => Some(End::Choose(entry)),
                // Without a gamepad there is no A to choose with.
                None => (!hands.pad).then_some(End::Close),
            };
        }
        None
    }
}

/// The direction of the held parts of the D-pad, y down, when one of them went
/// down this frame. Two parts together point between them.
fn dpad(pad: &MenuPad) -> Option<Vec2> {
    pad.direction()?;
    let held = Dir::ALL.into_iter().filter(|d| {
        let role = Role::Move(*d);
        pad.held.contains(&role) || pad.has(role)
    });
    Some(held.map(Dir::step).sum())
}

/// Whether the ring may be on the screen at all.
fn allowed(g: &crate::Game, windows: &MenuWindows, loading: bool) -> bool {
    let covered = windows
        .top()
        .is_some_and(|w| w.layer.is_modal() && w.id != *RING_ID);
    g.flash_hud
        && !covered
        && !loading
        && !g.creating
        && !g.menu.open
        && g.talk.is_none()
        && g.defeat.is_none()
        && !g.hud_out_of_sight()
        && !crate::charselect::active()
        && !crate::ccs::active()
}

/// Whether something keeps the other windows from opening. This is the rule of
/// `flash::input::pointer` for the keys that open them.
fn is_blocked(o: &Overlay, g: &crate::Game, action: Action) -> bool {
    if o.typing() {
        return true;
    }
    action != Action::Preferences
        && (g.flash_prefs_open
            || o.windows
                .any_custom_open_besides(&game_windows::GAME_KEY_IDS))
}

pub(crate) struct RingPlugin;

impl Plugin for RingPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<WindowRing>()
            .add_systems(
                PreUpdate,
                run.after(InputSystems)
                    .before(MenuFocusSet::Read)
                    .run_if(resource_exists::<crate::Game>)
                    .run_if(resource_exists::<UiScale>),
            )
            .add_systems(Update, draw.run_if(resource_exists::<UiScale>));
    }
}

/// The size of the screen in the units of [`Val::Px`].
fn screen_of(window: &Window, ui_scale: &UiScale) -> Vec2 {
    Vec2::new(window.width(), window.height()) / ui_scale.0.max(0.01)
}

/// The devices, as the ring reads them.
#[derive(bevy::ecs::system::SystemParam)]
struct Devices<'w, 's> {
    pads: Query<'w, 's, &'static Gamepad>,
    keys: ResMut<'w, ButtonInput<KeyCode>>,
    motion: Res<'w, AccumulatedMouseMotion>,
    time: Res<'w, Time<Real>>,
    windows: Query<'w, 's, &'static Window, With<PrimaryWindow>>,
    ui_scale: Res<'w, UiScale>,
}

#[allow(clippy::too_many_arguments)]
fn run(
    mut game: ResMut<crate::Game>,
    overlay: Option<Res<Overlay>>,
    mut devices: Devices,
    settings: Res<MenuFocusSettings>,
    focus: Res<MenuFocus>,
    loading: Query<(), With<crate::LoadingScreen>>,
    pickers: (
        Option<Res<viewer::chooser::Picker>>,
        Option<Res<crate::spawner::EnemyPicker>>,
    ),
    mut presses: MessageReader<MenuPress>,
    (mut windows, mut targets): (ResMut<MenuWindows>, ResMut<MenuTargets>),
    mut closing: ResMut<Closing>,
    mut ring: ResMut<WindowRing>,
) {
    let mut asked = false;
    if game.frame.pressed.contains(&Action::WindowRing) {
        game.frame.pressed.retain(|a| *a != Action::WindowRing);
        asked = true;
    }
    let mut shut = false;
    for press in presses.read() {
        match press.act {
            MenuAct::Ring => asked = true,
            MenuAct::Close if press.is_for(RING_ID) => shut = true,
            _ => {}
        }
    }
    let seconds = devices.time.delta_secs().min(0.25);

    if let Some((action, waited)) = ring.waiting {
        let blocked = overlay
            .as_deref()
            .is_some_and(|o| is_blocked(o, &game, action));
        if !blocked {
            game.frame.pressed.push(action);
            ring.waiting = None;
        } else {
            let waited = waited + seconds;
            ring.waiting = (waited < PATIENCE).then_some((action, waited));
        }
    }

    // With the menu focus switched off, the ring could not have the gamepad.
    // No other window opens beside the area picker and the enemy list.
    let picking = pickers.0.is_some() || pickers.1.is_some();
    let may = settings.enabled && !picking && allowed(&game, &windows, !loading.is_empty());
    if !ring.is_open() {
        if !asked || !may {
            return;
        }
        ring.open();
        let window = devices.windows.single().ok();
        windows.open(
            OpenWindow::new(RING_ID)
                .layer(Layer::List)
                .rect(window.map(|w| {
                    let scale = game.menu.hud_scale_value() * SCALE;
                    place(w, &devices.ui_scale, scale, ring.wheel.ring().radius)
                })),
        );
        // The stick must not scroll what is behind the ring.
        let traits = WindowTraits {
            own_stick: true,
            ..default()
        };
        targets.set_traits(RING_ID, traits);
        return;
    }
    if asked {
        ring.held = true;
    }
    // The Escape key closes the ring and does nothing else then.
    if devices.keys.just_pressed(KeyCode::Escape) {
        devices.keys.clear_just_pressed(KeyCode::Escape);
        shut = true;
    }
    // A fight or a conversation took the gamepad.
    let end = if shut || !may || !focus.has_pad() {
        Some(End::Close)
    } else {
        let pad = MenuPad::read(&devices.pads, settings.swap_a_and_b);
        let by_mouse = focus.device() == MenuDevice::Mouse;
        let height = devices.windows.single().map_or(1080.0, Window::height);
        let hands = Hands {
            held: pad.held.contains(&Role::Start) || game.mapper.is_held(Action::WindowRing),
            dpad: dpad(&pad),
            stick: pad.stick,
            motion: if by_mouse {
                devices.motion.delta / height.max(1.0)
            } else {
                Vec2::ZERO
            },
            accept: pad.has(Role::Accept),
            pad: !by_mouse,
            seconds,
        };
        ring.step(&hands)
    };
    let Some(end) = end else { return };
    ring.close();
    windows.close(RING_ID);
    if let End::Choose(entry) = end {
        let action = ENTRIES[entry].0;
        let blocked = overlay
            .as_deref()
            .is_some_and(|o| is_blocked(o, &game, action));
        if blocked {
            // Preferences and the like let no other window open beside them,
            // so they close first.
            closing.all = true;
            ring.waiting = Some((action, 0.0));
        } else {
            game.frame.pressed.push(action);
        }
    }
}

/// The square around the ring, in physical pixels.
fn place(window: &Window, ui_scale: &UiScale, scale: f32, radius: f32) -> Rect {
    let reach = ability_wheel::reach_of(screen_of(window, ui_scale), scale, radius);
    let pixels = window.scale_factor() * ui_scale.0.max(0.01);
    let middle = Vec2::new(
        window.physical_width() as f32,
        window.physical_height() as f32,
    ) * 0.5;
    Rect::from_center_half_size(middle, Vec2::splat(reach * pixels))
}

#[allow(clippy::too_many_arguments)]
fn draw(
    mut commands: Commands,
    ring: Res<WindowRing>,
    game: Option<Res<crate::Game>>,
    open: Res<MenuWindows>,
    windows: Query<&Window, With<PrimaryWindow>>,
    ui_scale: Res<UiScale>,
    (font, bold): (Option<Res<GameUiFont>>, Option<Res<GameUiFontBold>>),
    mut dots: Dots,
    mut picture: Local<Picture>,
) {
    let (true, Some(game), Ok(window)) = (ring.is_open(), game, windows.single()) else {
        picture.hide(&mut commands);
        return;
    };
    let names = ENTRIES.map(|(_, name, id)| (name, open.is_open(id).then_some("It is open now.")));
    let scale = game.menu.hud_scale_value() * SCALE;
    let screen = screen_of(window, &ui_scale);
    let view = ability_wheel::names_view(screen, scale, ring.wheel.ring(), &names);
    let fonts = [
        font.and_then(|f| f.0.clone()),
        bold.and_then(|f| f.0.clone()),
    ];
    picture.show(&mut commands, fonts, view, ring.wheel.pointer, &mut dots);
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: f32 = 1.0 / 60.0;

    /// The gamepad with Start held.
    fn holding() -> Hands {
        Hands {
            held: true,
            pad: true,
            seconds: FRAME,
            ..default()
        }
    }

    fn opened() -> WindowRing {
        let mut ring = WindowRing::default();
        ring.open();
        ring
    }

    fn chosen(end: Option<End>) -> Option<Action> {
        match end? {
            End::Choose(entry) => Some(ENTRIES[entry].0),
            End::Close => None,
        }
    }

    #[test]
    fn the_dpad_points_at_all_eight_windows() {
        let directions = [
            (0.0, -1.0),
            (1.0, -1.0),
            (1.0, 0.0),
            (1.0, 1.0),
            (0.0, 1.0),
            (-1.0, 1.0),
            (-1.0, 0.0),
            (-1.0, -1.0),
        ];
        for (entry, (x, y)) in directions.into_iter().enumerate() {
            let mut ring = opened();
            // One part of the D-pad always goes down first.
            for step in [Vec2::new(x, 0.0), Vec2::new(x, y)] {
                let hands = Hands {
                    dpad: Some(step),
                    ..holding()
                };
                assert_eq!(ring.step(&hands), None);
            }
            assert_eq!(ring.wheel.lit, Some(entry));
            // It stays lit without the D-pad, also after a while.
            for _ in 0..60 {
                assert_eq!(ring.step(&holding()), None);
            }
            let up = Hands {
                held: false,
                ..holding()
            };
            assert_eq!(ring.step(&up), Some(End::Choose(entry)));
        }
    }

    #[test]
    fn two_parts_of_the_dpad_point_between_them() {
        let up = Role::Move(Dir::Up);
        let right = Role::Move(Dir::Right);
        let mut pad = MenuPad {
            pressed: vec![right],
            held: vec![up, right],
            ..default()
        };
        assert_eq!(dpad(&pad), Some(Vec2::new(1.0, -1.0)));
        // Letting go of one of them points nowhere new.
        pad.pressed.clear();
        pad.held = vec![up];
        assert_eq!(dpad(&pad), None);
    }

    #[test]
    fn letting_go_of_start_opens_what_the_stick_lights() {
        let mut ring = opened();
        let right = Hands {
            stick: Vec2::X,
            ..holding()
        };
        assert_eq!(ring.step(&right), None);
        let up = Hands {
            held: false,
            ..right
        };
        assert_eq!(chosen(ring.step(&up)), Some(Action::Abilities));

        // A stick that is back in the middle has let go of the choice.
        let mut ring = opened();
        ring.step(&right);
        for _ in 0..20 {
            ring.step(&holding());
        }
        let up = Hands {
            held: false,
            ..holding()
        };
        assert_eq!(ring.step(&up), None);
        assert!(ring.is_open());
    }

    #[test]
    fn without_a_choice_the_ring_stays_and_a_chooses() {
        let mut ring = opened();
        let free = Hands {
            held: false,
            ..holding()
        };
        assert_eq!(ring.step(&free), None);
        let accept = Hands {
            accept: true,
            ..free
        };
        assert_eq!(ring.step(&accept), None, "nothing is lit");
        let down = Hands {
            stick: Vec2::NEG_Y,
            ..free
        };
        ring.step(&down);
        // The thumb leaves the stick for the button.
        for _ in 0..60 {
            assert_eq!(ring.step(&free), None);
        }
        assert_eq!(chosen(ring.step(&accept)), Some(Action::Map));
    }

    #[test]
    fn a_key_that_comes_up_without_a_choice_closes_the_ring() {
        let mut ring = opened();
        let key = Hands {
            pad: false,
            ..holding()
        };
        assert_eq!(ring.step(&key), None);
        let up = Hands { held: false, ..key };
        assert_eq!(ring.step(&up), Some(End::Close));
        // The mouse points while the key is held.
        let mut ring = opened();
        let left = Hands {
            motion: Vec2::new(-0.2, 0.0),
            ..key
        };
        ring.step(&left);
        assert_eq!(chosen(ring.step(&up)), Some(Action::Mail));
    }

    #[test]
    fn the_ring_fits_on_every_screen() {
        for (w, h) in [(640u32, 480u32), (1280, 800), (3840, 2160), (600, 1080)] {
            for ui in [0.5, 1.0, 2.0] {
                for hud in [0.5, 1.0, 1.5] {
                    let window = Window {
                        resolution: (w, h).into(),
                        ..default()
                    };
                    let radius = opened().wheel.ring().radius;
                    let at = place(&window, &UiScale(ui), hud * SCALE, radius);
                    assert!(at.min.min_element() >= -0.01, "{w}x{h} {ui} {hud}");
                    assert!(at.max.x <= w as f32 + 0.01 && at.max.y <= h as f32 + 0.01);
                }
            }
        }
    }

    /// The actions that `flash::input::pointer` would find.
    #[derive(Resource, Default)]
    struct Taken(Vec<Action>);

    fn take(mut game: ResMut<crate::Game>, mut taken: ResMut<Taken>) {
        taken.0.append(&mut game.frame.pressed);
    }

    /// The menus with a game and a gamepad, but without the HUD.
    struct Menus {
        app: App,
        pad: Entity,
    }

    impl Menus {
        fn new() -> Self {
            let mut app = App::new();
            let mut game = openhero_state::new_game(false);
            game.flash_hud = true;
            app.insert_resource(game)
                .init_resource::<Taken>()
                .init_resource::<ButtonInput<KeyCode>>()
                .init_resource::<ButtonInput<MouseButton>>()
                .init_resource::<AccumulatedMouseMotion>()
                .init_resource::<bevy::input::mouse::AccumulatedMouseScroll>()
                .init_resource::<UiScale>()
                .init_resource::<Time<Real>>()
                .add_plugins(super::super::MenuFocusPlugin)
                .add_systems(PreUpdate, take.after(MenuFocusSet::Read));
            app.world_mut().spawn((Window::default(), PrimaryWindow));
            let pad = app.world_mut().spawn(Gamepad::default()).id();
            Self { app, pad }
        }

        /// One frame in which these buttons go down and up.
        fn frame(&mut self, down: &[GamepadButton], up: &[GamepadButton]) {
            let mut pad = self.app.world_mut().get_mut::<Gamepad>(self.pad).unwrap();
            let buttons = pad.digital_mut();
            buttons.clear();
            down.iter().for_each(|b| buttons.press(*b));
            up.iter().for_each(|b| buttons.release(*b));
            self.app.update();
        }

        fn ask(&mut self) {
            let mut game = self.app.world_mut().resource_mut::<crate::Game>();
            game.frame.pressed = vec![Action::WindowRing];
        }

        fn is_open(&self) -> bool {
            let windows = self.app.world().resource::<MenuWindows>();
            let open = windows.is_open(RING_ID);
            assert_eq!(self.app.world().resource::<WindowRing>().is_open(), open);
            open
        }

        fn taken(&mut self) -> Vec<Action> {
            std::mem::take(&mut self.app.world_mut().resource_mut::<Taken>().0)
        }

        fn has_pad(&self) -> bool {
            self.app.world().resource::<MenuFocus>().has_pad()
        }
    }

    /// Tests of character select switch it on for the whole program, and the
    /// ring does not open over it. They hold this lock.
    fn alone() -> std::sync::MutexGuard<'static, ()> {
        crate::flash::LIVE_STATE_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    #[test]
    fn the_choice_arrives_as_the_windows_own_action_in_the_same_frame() {
        use GamepadButton as B;
        let _alone = alone();
        let mut menus = Menus::new();
        menus.frame(&[B::Start], &[]);
        assert!(!menus.is_open() && !menus.has_pad());
        menus.ask();
        menus.frame(&[], &[]);
        assert!(menus.is_open() && menus.has_pad());
        // Nobody else sees the action that opened it.
        assert!(menus.taken().is_empty());
        menus.frame(&[B::DPadRight], &[]);
        menus.frame(&[], &[B::DPadRight]);
        assert!(menus.taken().is_empty());
        menus.frame(&[], &[B::Start]);
        assert_eq!(menus.taken(), [Action::Abilities]);
        assert!(!menus.is_open() && !menus.has_pad());
        // The release of Start asks for nothing.
        menus.frame(&[], &[]);
        assert!(menus.taken().is_empty());
        assert!(!menus.app.world().resource::<crate::Game>().escape);
    }

    #[test]
    fn b_closes_the_ring_and_opens_nothing() {
        use GamepadButton as B;
        let _alone = alone();
        let mut menus = Menus::new();
        menus.frame(&[B::Start], &[]);
        menus.ask();
        menus.frame(&[], &[]);
        menus.frame(&[], &[B::Start]);
        assert!(menus.is_open(), "it stays without a choice");
        menus.frame(&[B::East], &[]);
        menus.frame(&[], &[B::East]);
        assert!(!menus.is_open());
        assert!(menus.taken().is_empty());
    }

    #[test]
    fn the_escape_key_closes_only_the_ring() {
        let _alone = alone();
        let mut menus = Menus::new();
        menus.frame(&[GamepadButton::Start], &[]);
        menus.ask();
        menus.frame(&[], &[]);
        menus
            .app
            .world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Escape);
        menus.frame(&[], &[]);
        assert!(!menus.is_open());
        let keys = menus.app.world().resource::<ButtonInput<KeyCode>>();
        assert!(!keys.just_pressed(KeyCode::Escape));
    }

    #[test]
    fn the_ring_stays_closed_over_a_question_and_with_the_menus_off() {
        let _alone = alone();
        let mut menus = Menus::new();
        let mut windows = menus.app.world_mut().resource_mut::<MenuWindows>();
        windows.open(OpenWindow::question("question"));
        menus.frame(&[GamepadButton::Start], &[]);
        menus.ask();
        menus.frame(&[], &[]);
        assert!(!menus.is_open());
        assert!(menus.taken().is_empty());

        let mut menus = Menus::new();
        let mut settings = menus.app.world_mut().resource_mut::<MenuFocusSettings>();
        settings.enabled = false;
        menus.frame(&[GamepadButton::Start], &[]);
        menus.ask();
        menus.frame(&[], &[]);
        assert!(!menus.is_open());
    }
}
