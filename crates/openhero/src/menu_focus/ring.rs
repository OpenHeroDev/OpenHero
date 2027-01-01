//! The ring of windows. Holding its button opens it, and it opens one of eight
//! windows. It is the ability wheel's drawing with names in place of icons.
//!
//! The button is the left bumper, unless the player chose another one on the Key
//! Bindings page ([`input::Profile::ring_buttons`]).
//!
//! # Choosing
//!
//! The D-pad and the right stick light an entry. The eight entries stand where
//! the eight directions of the D-pad point. Letting go of the button opens the
//! lit one. B closes the ring. If no entry is lit when the button comes up, the
//! player's [`WindowRingStyle`] decides what happens.
//!
//! - [`WindowRingStyle::StayOpen`]: the ring stays, and A opens what is lit.
//! - [`WindowRingStyle::HoldAndRelease`]: the ring closes and opens nothing.
//!
//! In the second style the middle means "no window", so two more rules apply.
//!
//! - A stick springs back to the middle when the thumb leaves it. Players often
//!   let go of the stick just before the button, and still mean the entry. That
//!   entry stays lit for [`SPRANG_BACK`]. If the thumb itself brings the stick
//!   back to the middle, the entry goes dark at once. [`Thumb`] tells the two
//!   apart by the speed of the stick.
//! - The D-pad has no middle of its own. A press away from the lit entry goes
//!   back to the middle first, and the next press lights the entry there.
//!
//! What is lit is always what letting go opens.
//!
//! The left stick moves the character and never chooses. The ability wheel has
//! the same rule, and the gamepad's left stick stays with the game while any
//! window is open. The D-pad is under the same thumb, so a player who holds the
//! bumper chooses with either thumb.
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
//! The menus never saw the button go down, or have already counted it as held.
//! Its release is therefore no tap, and the Escape menu stays closed. The game
//! ignores the button until it was let go.

use bevy::input::InputSystems;
use bevy::input::gamepad::Gamepad;
use bevy::input::mouse::AccumulatedMouseMotion;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use input::options::WindowRingStyle;
use input::{Action, PadButton, Window as W};
use openhero_state::pad_button_is_down;
use play::wheel::{STICK_CENTRE, Wheel};

use super::device::{MenuPad, Role, STICK_DEAD};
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

/// How long an entry stays lit after the stick sprang back to the middle, in
/// seconds. It is only for [`WindowRingStyle::HoldAndRelease`]. SWTOR has no
/// such ring, so this and [`THUMB_SPEED`] are OpenHero's own choice.
const SPRANG_BACK: f32 = 0.25;

/// A stick that comes back faster than this has left the thumb, in full tilts
/// per second.
const THUMB_SPEED: f32 = 8.0;

/// The longest frame that says something about the stick's speed, in seconds.
const THUMB_FRAME: f32 = 0.05;

/// The entries, clockwise from the top. The last part is the name the open
/// window has in [`MenuWindows`].
const ENTRIES: [(Action, &str, &str); 8] = [
    (
        Action::Window(W::CharacterSheet),
        "Character",
        sheet_ui::CHARACTER_ID,
    ),
    (Action::Inventory, "Inventory", sheet_ui::INVENTORY_ID),
    (
        Action::Window(W::Abilities),
        "Abilities",
        game_windows::ABILITIES_ID,
    ),
    (
        Action::Window(W::MissionLog),
        "Mission Log",
        ids::MISSION_LOG,
    ),
    (Action::Map, "Map", ids::MAP),
    (
        Action::Window(W::Companions),
        "Companions",
        "AllianceWindow",
    ),
    (Action::Window(W::Mail), "Mail", "Mail"),
    (
        Action::Window(W::Preferences),
        "Preferences",
        ids::PREFERENCES,
    ),
];

/// Watches how fast the right stick comes back.
#[derive(Debug, Default)]
pub(super) struct Thumb {
    /// The stick's tilt, but it falls no faster than [`THUMB_SPEED`].
    tilt: f32,
    /// The stick was pushed in the frame before.
    pushed: bool,
    /// The stick came back to the middle by itself.
    sprang: bool,
}

impl Thumb {
    /// Whether the stick is on its way back without the thumb. Its direction
    /// means nothing then.
    pub(super) fn has_left(&mut self, stick: Vec2, seconds: f32) -> bool {
        // [`MenuPad`] gives no tilt below its dead zone, so the last step to
        // zero says nothing about the speed.
        let tilt = stick.length().max(STICK_DEAD);
        let slowest = self.tilt - THUMB_SPEED * seconds.min(THUMB_FRAME);
        self.tilt = tilt.max(slowest);
        let left = self.tilt > tilt + 0.02;
        let pushed = tilt >= STICK_CENTRE;
        if self.pushed && !pushed {
            self.sprang = left;
        }
        self.pushed = pushed;
        left
    }

    /// How long the entry stays lit with the stick in the middle, in seconds.
    fn keeps(&self) -> f32 {
        if self.sprang { SPRANG_BACK } else { 0.0 }
    }
}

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
    /// The gamepad buttons that were down for it when it opened. The menus have
    /// the gamepad while the ring is open, so the game's [`input::Mapper`] does
    /// not know about them any more.
    buttons: Vec<PadButton>,
    thumb: Thumb,
    /// A choice that waits until the windows that are in its way have closed,
    /// and for how long already.
    waiting: Option<(Action, f32)>,
}

impl WindowRing {
    pub(super) fn is_open(&self) -> bool {
        self.wheel.open
    }

    /// The gamepad button whose release ends the ring, and whether the release
    /// opens a window. There is none after the button came up.
    pub(super) fn waits_for(&self) -> Option<(PadButton, bool)> {
        let button = self.buttons.first().filter(|_| self.is_open() && self.held);
        button.map(|b| (*b, self.wheel.lit.is_some()))
    }

    fn open(&mut self) {
        self.wheel
            .set_entries(vec![ENTRIES.len()], vec![0; ENTRIES.len()]);
        self.wheel.open();
        self.held = true;
        self.thumb = Thumb::default();
        self.waiting = None;
    }

    fn close(&mut self) {
        self.wheel.cancel();
        self.held = false;
    }

    /// Works out one frame of the open ring.
    fn step(&mut self, hands: &Hands, style: WindowRingStyle) -> Option<End> {
        let closes = style == WindowRingStyle::HoldAndRelease;
        if let Some(to) = hands.dpad.and_then(Vec2::try_normalize) {
            // The pointer stays there until something else moves it.
            let at = Vec2::from(self.wheel.pointer);
            let away = self.wheel.lit.is_some() && at.normalize_or_zero().dot(to) < -0.95;
            let goal = if closes && away {
                Vec2::ZERO
            } else {
                to * DPAD_REACH
            };
            let by = goal - at;
            self.wheel.point(by.x, by.y);
        }
        self.wheel.point(hands.motion.x, hands.motion.y);
        let left = self.thumb.has_left(hands.stick, hands.seconds);
        // On its way back the stick could light an entry beside the chosen one.
        let on_its_way = left && self.thumb.pushed && self.wheel.lit.is_some();
        if !closes || !on_its_way {
            self.wheel.stick(hands.stick.x, -hands.stick.y);
        }
        if closes {
            self.wheel.tick_for(hands.seconds, self.thumb.keeps());
        } else if self.held {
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
                None => (closes || !hands.pad).then_some(End::Close),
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

/// The buttons of the ring that are down now.
fn buttons_down<'a>(
    settings: &MenuFocusSettings,
    pads: impl IntoIterator<Item = &'a Gamepad>,
) -> Vec<PadButton> {
    let mut down = vec![];
    for pad in pads {
        for button in settings.ring_buttons.iter().map(|r| r.button) {
            if !down.contains(&button) && pad_button_is_down(pad, button) {
                down.push(button);
            }
        }
    }
    down
}

/// Whether a ring may be on the screen at all. `id` is its own name among the
/// windows.
pub(super) fn allowed(g: &crate::Game, windows: &MenuWindows, loading: bool, id: &str) -> bool {
    let covered = windows
        .top()
        .is_some_and(|w| w.layer.is_modal() && w.id != *id);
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
    action != Action::Window(W::Preferences)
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
pub(super) fn screen_of(window: &Window, ui_scale: &UiScale) -> Vec2 {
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
    let may =
        settings.enabled && !picking && allowed(&game, &windows, !loading.is_empty(), RING_ID);
    if !ring.is_open() {
        if !asked || !may {
            return;
        }
        ring.open();
        ring.buttons = buttons_down(&settings, devices.pads);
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
        ring.buttons = buttons_down(&settings, devices.pads);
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
        let pad = MenuPad::read(devices.pads, &settings);
        let by_mouse = focus.device() == MenuDevice::Mouse;
        let height = devices.windows.single().map_or(1080.0, Window::height);
        let down = |b: &PadButton| devices.pads.iter().any(|pad| pad_button_is_down(pad, *b));
        let hands = Hands {
            held: ring.buttons.iter().any(down) || game.mapper.is_held(Action::WindowRing),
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
        ring.step(&hands, settings.window_ring)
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
pub(super) fn place(window: &Window, ui_scale: &UiScale, scale: f32, radius: f32) -> Rect {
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
    const STAY: WindowRingStyle = WindowRingStyle::StayOpen;
    const HOLD: WindowRingStyle = WindowRingStyle::HoldAndRelease;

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
                assert_eq!(ring.step(&hands, STAY), None);
            }
            assert_eq!(ring.wheel.lit, Some(entry));
            // It stays lit without the D-pad, also after a while.
            for _ in 0..60 {
                assert_eq!(ring.step(&holding(), STAY), None);
            }
            let up = Hands {
                held: false,
                ..holding()
            };
            assert_eq!(ring.step(&up, STAY), Some(End::Choose(entry)));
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
        assert_eq!(ring.step(&right, STAY), None);
        let up = Hands {
            held: false,
            ..right
        };
        assert_eq!(
            chosen(ring.step(&up, STAY)),
            Some(Action::Window(W::Abilities))
        );

        // A stick that is back in the middle has let go of the choice.
        let mut ring = opened();
        ring.step(&right, STAY);
        for _ in 0..20 {
            ring.step(&holding(), STAY);
        }
        let up = Hands {
            held: false,
            ..holding()
        };
        assert_eq!(ring.step(&up, STAY), None);
        assert!(ring.is_open());
    }

    #[test]
    fn without_a_choice_the_ring_stays_and_a_chooses() {
        let mut ring = opened();
        let free = Hands {
            held: false,
            ..holding()
        };
        assert_eq!(ring.step(&free, STAY), None);
        let accept = Hands {
            accept: true,
            ..free
        };
        assert_eq!(ring.step(&accept, STAY), None, "nothing is lit");
        let down = Hands {
            stick: Vec2::NEG_Y,
            ..free
        };
        ring.step(&down, STAY);
        // The thumb leaves the stick for the button.
        for _ in 0..60 {
            assert_eq!(ring.step(&free, STAY), None);
        }
        assert_eq!(chosen(ring.step(&accept, STAY)), Some(Action::Map));
    }

    #[test]
    fn a_key_that_comes_up_without_a_choice_closes_the_ring() {
        let mut ring = opened();
        let key = Hands {
            pad: false,
            ..holding()
        };
        assert_eq!(ring.step(&key, STAY), None);
        let up = Hands { held: false, ..key };
        assert_eq!(ring.step(&up, STAY), Some(End::Close));
        // The mouse points while the key is held.
        let mut ring = opened();
        let left = Hands {
            motion: Vec2::new(-0.2, 0.0),
            ..key
        };
        ring.step(&left, STAY);
        assert_eq!(chosen(ring.step(&up, STAY)), Some(Action::Window(W::Mail)));
    }

    /// The ring in [`HOLD`] with its button down and the stick to the right,
    /// long enough for a clear choice.
    fn pointing_right() -> WindowRing {
        let mut ring = opened();
        for _ in 0..30 {
            assert_eq!(ring.step(&tilted(Vec2::X), HOLD), None);
        }
        assert_eq!(lit(&ring), Some(Action::Window(W::Abilities)));
        ring
    }

    fn tilted(stick: Vec2) -> Hands {
        Hands { stick, ..holding() }
    }

    fn lit(ring: &WindowRing) -> Option<Action> {
        ring.wheel.lit.map(|entry| ENTRIES[entry].0)
    }

    /// Lets go of the button with the stick there.
    fn let_go(ring: &mut WindowRing, stick: Vec2) -> Option<End> {
        let up = Hands {
            held: false,
            ..tilted(stick)
        };
        ring.step(&up, HOLD)
    }

    #[test]
    fn hold_and_release_opens_what_the_stick_points_at() {
        let mut ring = pointing_right();
        assert_eq!(
            chosen(let_go(&mut ring, Vec2::X)),
            Some(Action::Window(W::Abilities))
        );
        // The choice can change until the button comes up.
        let mut ring = pointing_right();
        ring.step(&tilted(Vec2::NEG_Y), HOLD);
        assert_eq!(chosen(let_go(&mut ring, Vec2::NEG_Y)), Some(Action::Map));
        // Nothing was ever chosen.
        let mut ring = opened();
        assert_eq!(ring.step(&holding(), HOLD), None);
        assert_eq!(let_go(&mut ring, Vec2::ZERO), Some(End::Close));
    }

    #[test]
    fn hold_and_release_keeps_the_choice_of_a_stick_that_springs_back() {
        // The stick leaves the thumb and is in the middle after 30 to 50
        // milliseconds. On its way it points a little to the side.
        let back = [Vec2::new(0.55, 0.45), Vec2::new(0.1, 0.1), Vec2::ZERO];
        for frames in [1, 6, 12] {
            let mut ring = pointing_right();
            for stick in back.into_iter().chain([Vec2::ZERO; 12]).take(frames) {
                assert_eq!(ring.step(&tilted(stick), HOLD), None);
                assert_eq!(lit(&ring), Some(Action::Window(W::Abilities)), "{frames}");
            }
            let end = let_go(&mut ring, Vec2::ZERO);
            assert_eq!(chosen(end), Some(Action::Window(W::Abilities)), "{frames}");
        }
        // After that the middle counts.
        let mut ring = pointing_right();
        for _ in 0..20 {
            ring.step(&holding(), HOLD);
        }
        assert_eq!(lit(&ring), None);
        assert_eq!(let_go(&mut ring, Vec2::ZERO), Some(End::Close));
    }

    #[test]
    fn hold_and_release_opens_nothing_after_a_return_to_the_middle() {
        // The thumb brings the stick back in a fifth of a second or slower. The
        // entry is dark as soon as the stick is in the middle, at any frame
        // rate.
        for frame in [1.0 / 30.0, FRAME, 1.0 / 144.0] {
            for seconds in [0.2, 0.4, 1.0] {
                let mut ring = pointing_right();
                let mut tilt = 1.0;
                while tilt > 0.0 {
                    tilt = f32::max(tilt - frame / seconds, 0.0);
                    // The dead zone of `MenuPad`.
                    let stick = if tilt > STICK_DEAD { tilt } else { 0.0 };
                    let hands = Hands {
                        seconds: frame,
                        ..tilted(Vec2::X * stick)
                    };
                    assert_eq!(ring.step(&hands, HOLD), None);
                    let on = tilt >= STICK_CENTRE;
                    assert_eq!(lit(&ring).is_some(), on, "{frame} {seconds} {tilt}");
                }
                assert_eq!(let_go(&mut ring, Vec2::ZERO), Some(End::Close));
            }
        }
    }

    #[test]
    fn hold_and_release_follows_a_quick_change_to_the_other_side() {
        let mut ring = pointing_right();
        for x in [0.3, -0.5, -1.0, -1.0] {
            ring.step(&tilted(Vec2::X * x), HOLD);
        }
        assert_eq!(
            chosen(let_go(&mut ring, Vec2::NEG_X)),
            Some(Action::Window(W::Mail))
        );
    }

    #[test]
    fn hold_and_release_works_with_the_dpad_alone() {
        let press = |x: f32, y: f32| Hands {
            dpad: Some(Vec2::new(x, y)),
            ..holding()
        };
        let mut ring = opened();
        ring.step(&press(0.0, -1.0), HOLD);
        // The entry stays lit without the D-pad.
        for _ in 0..60 {
            assert_eq!(ring.step(&holding(), HOLD), None);
        }
        assert_eq!(lit(&ring), Some(Action::Window(W::CharacterSheet)));
        // Down goes back to the middle, and then to the entry there.
        ring.step(&press(0.0, 1.0), HOLD);
        assert_eq!(lit(&ring), None);
        ring.step(&press(0.0, 1.0), HOLD);
        assert_eq!(lit(&ring), Some(Action::Map));
        ring.step(&press(1.0, 0.0), HOLD);
        assert_eq!(lit(&ring), Some(Action::Window(W::Abilities)));
        ring.step(&press(-1.0, 0.0), HOLD);
        assert_eq!(let_go(&mut ring, Vec2::ZERO), Some(End::Close));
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

        fn set_style(&mut self, style: WindowRingStyle) {
            let mut settings = self.app.world_mut().resource_mut::<MenuFocusSettings>();
            settings.window_ring = style;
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
        assert_eq!(menus.taken(), [Action::Window(W::Abilities)]);
        assert!(!menus.is_open() && !menus.has_pad());
        // The release of Start asks for nothing.
        menus.frame(&[], &[]);
        assert!(menus.taken().is_empty());
        assert!(!menus.app.world().resource::<crate::Game>().escape);
    }

    #[test]
    fn hold_and_release_ends_with_the_button_also_without_a_choice() {
        use GamepadButton as B;
        let _alone = alone();
        for (choice, opens) in [
            (None, None),
            (Some(B::DPadRight), Some(Action::Window(W::Abilities))),
        ] {
            let mut menus = Menus::new();
            menus.set_style(HOLD);
            menus.frame(&[B::Start], &[]);
            menus.ask();
            menus.frame(&[], &[]);
            assert!(menus.is_open());
            if let Some(button) = choice {
                menus.frame(&[button], &[]);
                menus.frame(&[], &[button]);
            }
            assert!(menus.is_open() && menus.taken().is_empty());
            menus.frame(&[], &[B::Start]);
            assert!(!menus.is_open() && !menus.has_pad());
            assert_eq!(menus.taken(), Vec::from_iter(opens));
            menus.frame(&[], &[]);
            assert!(menus.taken().is_empty());
            assert!(!menus.app.world().resource::<crate::Game>().escape);
        }
    }

    #[test]
    fn the_ring_follows_the_button_that_the_player_gave_it() {
        use GamepadButton as B;
        let _alone = alone();
        for (button, name) in [
            (B::Select, PadButton::Select),
            (B::RightThumb, PadButton::RightStick),
        ] {
            for style in [STAY, HOLD] {
                let mut menus = Menus::new();
                menus.set_style(style);
                let mut profile = input::Profile::gamepad_action();
                profile.bind(
                    input::Source::Pad(name),
                    Default::default(),
                    Action::WindowRing,
                );
                let mut settings = menus.app.world_mut().resource_mut::<MenuFocusSettings>();
                settings.ring_buttons = profile.ring_buttons();
                menus.frame(&[button], &[]);
                menus.ask();
                menus.frame(&[], &[]);
                // The game's mapper has let go of the gamepad by now.
                for _ in 0..5 {
                    menus.frame(&[], &[]);
                    assert!(menus.is_open());
                    let ring = menus.app.world().resource::<WindowRing>();
                    assert_eq!(ring.waits_for(), Some((name, false)));
                }
                menus.frame(&[], &[button]);
                assert_eq!(menus.is_open(), style == STAY);
                assert!(menus.taken().is_empty());
                let ring = menus.app.world().resource::<WindowRing>();
                assert_eq!(ring.waits_for(), None);
            }
        }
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
