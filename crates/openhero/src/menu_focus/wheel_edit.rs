//! The ability wheel's edit mode. In the open wheel a click of the right stick
//! opens it, or a click of the mouse wheel. The wheel then stays without its
//! button, and the player rearranges what stands on it.
//!
//! - The right stick, the D-pad and the mouse light a place.
//! - X picks up what stands there. X at another place swaps the two, and X at
//!   the same place puts it back. With a mouse that is the left button.
//! - A keeps the new order, and so does the Enter key.
//! - B goes back to the order from before, and so does the Escape key.
//! - LB and RB turn a ring that is too long to show every place at once.
//!
//! Each place that a quick key uses shows that key's gamepad button. It shows a
//! number if no gamepad button has the key, or while the player uses the mouse
//! and the keyboard. Outside the edit mode no place shows anything. The middle
//! of the open wheel only shows the gamepad button of the lit entry.
//!
//! The edit mode is a window of the menus, as [`super::ring`] is. The menus have
//! the gamepad while it is open, so its buttons do nothing in the game. It keeps
//! the gamepad when a fight starts.

use bevy::input::InputSystems;
use bevy::input::gamepad::Gamepad;
use bevy::input::mouse::AccumulatedMouseMotion;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use input::options::PAD;
use input::{Action, PadButton, Profile, Source};
use play::wheel::Wheel;
use viewer::wheel_places::WheelSlot;
use viewer_combat::combat_input::quick_key_place;

use super::device::{MenuPad, Role};
use super::nav::Dir;
use super::ring::{Thumb, allowed, place, screen_of};
use super::symbols::{self, Family, PadSymbols};
use super::{
    Layer, MenuAct, MenuDevice, MenuFocus, MenuFocusSet, MenuFocusSettings, MenuPress, MenuTargets,
    MenuWindows, OpenWindow, WindowTraits,
};
use crate::flash::ability_wheel::{self, Dots, Edit, Icons, Picture, Tag};
use crate::flash::inventory_ui::PlayerInventory;
use crate::flash::{GameUiFont, GameUiFontBold};

/// The edit mode's name among the windows.
pub(crate) const WHEEL_EDIT_ID: &str = "openhero_wheel_edit";

/// How many places LB and RB turn a long ring by.
const TURN: i32 = 4;

/// How many quick keys the keyboard has. Their places have a number when no
/// gamepad button belongs to them.
const QUICK_KEYS: usize = 12;

/// What the player's hands do in one frame.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Hands {
    /// The D-pad's step along the ring. 1 is clockwise.
    step: i32,
    /// The right stick, up positive.
    stick: Vec2,
    /// The mouse's motion in parts of the screen's height, while the mouse is
    /// in use.
    motion: Vec2,
    /// LB is -1 and RB is 1.
    turn: i32,
    /// Picks up and puts down.
    pick: bool,
    save: bool,
    cancel: bool,
    seconds: f32,
}

/// How the edit mode ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Save,
    Cancel,
}

/// What the hint bar has to know.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Editing {
    pub carries: bool,
    /// The ring does not show every place at once.
    pub turns: bool,
}

#[derive(Resource, Default)]
pub(super) struct WheelEdit {
    wheel: Wheel,
    /// What stands in each place.
    order: Vec<WheelSlot>,
    /// The order when the edit mode opened.
    before: Vec<WheelSlot>,
    /// The place whose entry the player picked up.
    carried: Option<usize>,
    thumb: Thumb,
}

impl WheelEdit {
    pub(super) fn now(&self) -> Option<Editing> {
        self.wheel.open.then(|| Editing {
            carries: self.carried.is_some(),
            turns: self.wheel.ring().turns,
        })
    }

    fn open(&mut self, order: Vec<WheelSlot>) {
        self.wheel
            .set_entries(vec![order.len()], vec![0; order.len()]);
        self.wheel.open();
        self.before.clone_from(&order);
        self.order = order;
        self.carried = None;
        self.thumb = Thumb::default();
    }

    /// Lights the place `steps` further along the ring.
    fn walk(&mut self, steps: i32) {
        let shown = self.wheel.ring().entries;
        if shown.is_empty() {
            return;
        }
        let goal = match shown.iter().position(|place| place.lit) {
            Some(lit) => (lit as i32 + steps).rem_euclid(shown.len() as i32) as usize,
            None => 0,
        };
        // The pointer stays there until something else moves it.
        let by = Vec2::from(shown[goal].centre) - Vec2::from(self.wheel.pointer);
        self.wheel.point(by.x, by.y);
    }

    /// Works out one frame.
    fn step(&mut self, hands: &Hands) -> Option<End> {
        if hands.cancel {
            return Some(End::Cancel);
        }
        if hands.step != 0 {
            self.walk(hands.step);
        }
        self.wheel.point(hands.motion.x, hands.motion.y);
        // The same thumb presses X, so the lit place stays when the stick
        // springs back. On its way back the stick points at nothing.
        if !self.thumb.has_left(hands.stick, hands.seconds) || self.wheel.lit.is_none() {
            self.wheel.stick(hands.stick.x, -hands.stick.y);
        }
        self.wheel.scroll(hands.turn * TURN);
        if hands.pick
            && let Some(lit) = self.wheel.lit
        {
            match self.carried.take() {
                None => self.carried = Some(lit),
                // The same place puts it back.
                Some(from) => self.order.swap(from, lit),
            }
        }
        hands.save.then_some(End::Save)
    }

    /// What X does at the lit place, in a sentence.
    fn note(&self) -> String {
        let does = match self.carried {
            None => "pick it up".to_string(),
            Some(from) if self.wheel.lit == Some(from) => "put it back".into(),
            Some(from) => match self.order[from] {
                WheelSlot::Ability(id) => {
                    format!("swap it with {}", crate::armory::effect_text(id).name)
                }
                WheelSlot::Items(_) => "swap it with the items".into(),
            },
        };
        if symbols::pad_in_use() {
            symbols::press_to(Role::Second, &does)
        } else {
            format!("Click to {does}.")
        }
    }
}

/// The gamepad buttons of the quick key that uses a place. All but the last one
/// have to be held. A quick key with several has the one with the fewest.
fn buttons_of(pad: &Profile, at: usize) -> Option<Vec<PadButton>> {
    use PadButton as P;
    let buttons = pad.binds.iter().filter_map(|(binding, action)| {
        let Action::Slot { bar, slot } = *action else {
            return None;
        };
        let (Source::Pad(button) | Source::PadHold(button)) = binding.source else {
            return None;
        };
        if quick_key_place(bar, slot) != at {
            return None;
        }
        let when = binding.when;
        let held = [
            (when.lt, P::LeftTrigger),
            (when.rt, P::RightTrigger),
            (when.lb, P::LeftBumper),
            (when.rb, P::RightBumper),
        ];
        let held = held.into_iter().filter(|(held, _)| *held).map(|(_, b)| b);
        Some(held.chain([button]).collect::<Vec<_>>())
    });
    buttons.min_by_key(|buttons| (buttons.len(), format!("{buttons:?}")))
}

/// The gamepad buttons of the quick key that uses `slot`, while the player uses
/// the gamepad.
pub(crate) fn quick_buttons(g: &crate::Game, slot: WheelSlot) -> Option<Vec<PadButton>> {
    if g.frame.last_device != input::Device::Gamepad {
        return None;
    }
    let at = g.wheel_places.now.iter().position(|place| *place == slot)?;
    buttons_of(g.mapper.profiles.get(PAD)?, at)
}

/// What stands beside each of `count` places. `pad` is there while the player
/// uses the gamepad.
fn tags(pad: Option<(&Profile, Family)>, count: usize) -> Vec<Option<Tag>> {
    let tag = |at| {
        let buttons = pad.and_then(|(pad, family)| Some((family, buttons_of(pad, at)?)));
        match buttons {
            Some((family, buttons)) => Some(Tag::Buttons(family, buttons)),
            None => (at < QUICK_KEYS).then_some(Tag::Number(at + 1)),
        }
    };
    (0..count).map(tag).collect()
}

pub(crate) struct WheelEditPlugin;

impl Plugin for WheelEditPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<WheelEdit>()
            .add_systems(
                PreUpdate,
                run.after(InputSystems)
                    .before(MenuFocusSet::Read)
                    .run_if(resource_exists::<crate::Game>)
                    .run_if(resource_exists::<UiScale>),
            )
            .add_systems(
                Update,
                draw.run_if(resource_exists::<UiScale>)
                    .run_if(resource_exists::<Assets<Image>>),
            );
    }
}

/// The devices, as the edit mode reads them.
#[derive(bevy::ecs::system::SystemParam)]
struct Devices<'w, 's> {
    pads: Query<'w, 's, &'static Gamepad>,
    keys: ResMut<'w, ButtonInput<KeyCode>>,
    mouse: Res<'w, ButtonInput<MouseButton>>,
    motion: Res<'w, AccumulatedMouseMotion>,
    time: Res<'w, Time<Real>>,
    windows: Query<'w, 's, &'static Window, With<PrimaryWindow>>,
    ui_scale: Res<'w, UiScale>,
}

impl Devices<'_, '_> {
    /// Whether a key went down. The game does not see the press then.
    fn take(&mut self, key: KeyCode) -> bool {
        self.keys.clear_just_pressed(key)
    }

    fn hands(&mut self, settings: &MenuFocusSettings, by_mouse: bool) -> Hands {
        let pad = MenuPad::read(self.pads, settings);
        let height = self.windows.single().map_or(1080.0, Window::height);
        let [enter, number_enter, escape] =
            [KeyCode::Enter, KeyCode::NumpadEnter, KeyCode::Escape].map(|key| self.take(key));
        Hands {
            step: match pad.direction() {
                Some(Dir::Right | Dir::Down) => 1,
                Some(Dir::Left | Dir::Up) => -1,
                None => 0,
            },
            stick: pad.stick,
            motion: if by_mouse {
                self.motion.delta / height.max(1.0)
            } else {
                Vec2::ZERO
            },
            turn: i32::from(pad.has(Role::Tab(1))) - i32::from(pad.has(Role::Tab(-1))),
            pick: pad.has(Role::Second) || self.mouse.just_pressed(MouseButton::Left),
            save: pad.has(Role::Accept) || enter || number_enter,
            cancel: pad.has(Role::Back) || escape,
            seconds: self.time.delta_secs().min(0.25),
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run(
    mut game: ResMut<crate::Game>,
    mut devices: Devices,
    settings: Res<MenuFocusSettings>,
    focus: Res<MenuFocus>,
    loading: Query<(), With<crate::LoadingScreen>>,
    mut presses: MessageReader<MenuPress>,
    (mut windows, mut targets): (ResMut<MenuWindows>, ResMut<MenuTargets>),
    mut edit: ResMut<WheelEdit>,
) {
    let asked = std::mem::take(&mut game.wheel_places.edit_asked);
    let closed = presses
        .read()
        .filter(|press| press.act == MenuAct::Close && press.is_for(WHEEL_EDIT_ID))
        .count()
        > 0;
    // With the menu focus switched off, the edit mode could not have the gamepad.
    let may = settings.enabled
        && game.menu.gameplay.ability_wheel
        && allowed(&game, &windows, !loading.is_empty(), WHEEL_EDIT_ID);
    if edit.now().is_none() {
        if !asked || !may {
            return;
        }
        edit.open(ability_wheel::places(&game).1);
        let scale = game.menu.hud_scale_value();
        let radius = edit.wheel.ring().radius;
        let window = devices.windows.single().ok();
        let mut wheel = OpenWindow::new(WHEEL_EDIT_ID)
            .layer(Layer::List)
            .rect(window.map(|w| place(w, &devices.ui_scale, scale, radius)));
        wheel.keeps_pad = true;
        windows.open(wheel);
        let traits = WindowTraits {
            own_stick: true,
            ..default()
        };
        targets.set_traits(WHEEL_EDIT_ID, traits);
        game.wheel_places.editing = true;
        return;
    }
    let end = if closed || !may || !focus.has_pad() {
        Some(End::Cancel)
    } else {
        let by_mouse = focus.device() == MenuDevice::Mouse;
        let hands = devices.hands(&settings, by_mouse);
        edit.step(&hands)
    };
    let Some(end) = end else { return };
    edit.wheel.cancel();
    windows.close(WHEEL_EDIT_ID);
    game.wheel_places.editing = false;
    if end == End::Save && edit.order != edit.before {
        game.wheel_places.layout.clone_from(&edit.order);
        crate::charselect::save_loadouts(&game);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw(
    mut commands: Commands,
    edit: Res<WheelEdit>,
    game: Option<Res<crate::Game>>,
    inventory: Option<Res<PlayerInventory>>,
    (symbols, install): (Res<PadSymbols>, Option<Res<viewer::SharedInstall>>),
    windows: Query<&Window, With<PrimaryWindow>>,
    ui_scale: Res<UiScale>,
    (font, bold): (Option<Res<GameUiFont>>, Option<Res<GameUiFontBold>>),
    mut images: ResMut<Assets<Image>>,
    mut dots: Dots,
    (mut picture, mut icons): (Local<Picture>, Local<Icons>),
) {
    let (true, Some(game), Ok(window)) = (edit.wheel.open, game, windows.single()) else {
        picture.hide(&mut commands);
        return;
    };
    let by_pad = symbols::pad_in_use();
    let pad = game.mapper.profiles.get(PAD).filter(|_| by_pad);
    let tags = tags(pad.map(|pad| (pad, symbols.family)), edit.order.len());
    let choose = if by_pad {
        "Choose a place with the right stick or the D-pad."
    } else {
        "Move the mouse to choose a place."
    };
    let shown = Edit {
        order: &edit.order,
        carried: edit.carried,
        tags: &tags,
        note: edit.note(),
        idle: ["Edit the ability wheel".into(), choose.into()],
    };
    let view = ability_wheel::edit_view(
        &game,
        inventory.as_deref(),
        screen_of(window, &ui_scale),
        edit.wheel.ring(),
        &shown,
        |name| icons.get(name, install.as_deref(), &mut images),
    );
    let fonts = [
        font.and_then(|f| f.0.clone()),
        bold.and_then(|f| f.0.clone()),
    ];
    picture.show(&mut commands, fonts, view, edit.wheel.pointer, &mut dots);
}

#[cfg(test)]
mod tests {
    use super::*;
    use input::{Binding, Modifiers};
    use play::AbilityId;

    const FRAME: f32 = 1.0 / 60.0;

    fn slots(numbers: &[u64]) -> Vec<WheelSlot> {
        let ability = |n: &u64| WheelSlot::Ability(AbilityId(*n));
        numbers.iter().map(ability).collect()
    }

    fn opened(count: u64) -> WheelEdit {
        let mut edit = WheelEdit::default();
        edit.open(slots(&(0..count).collect::<Vec<_>>()));
        edit
    }

    fn idle() -> Hands {
        Hands {
            seconds: FRAME,
            ..default()
        }
    }

    fn walk(edit: &mut WheelEdit, steps: i32) {
        for _ in 0..steps.abs() {
            let step = steps.signum();
            assert_eq!(edit.step(&Hands { step, ..idle() }), None);
        }
    }

    fn pick(edit: &mut WheelEdit) {
        assert_eq!(
            edit.step(&Hands {
                pick: true,
                ..idle()
            }),
            None
        );
    }

    #[test]
    fn picking_up_and_putting_down_swaps_two_places() {
        let mut edit = opened(8);
        // Nothing is lit yet, so there is nothing to pick up.
        pick(&mut edit);
        assert_eq!(edit.carried, None);
        walk(&mut edit, 1);
        assert_eq!(edit.wheel.lit, Some(0));
        pick(&mut edit);
        assert_eq!(edit.carried, Some(0));
        walk(&mut edit, 3);
        assert_eq!(edit.wheel.lit, Some(3));
        assert_eq!(edit.order, edit.before);
        pick(&mut edit);
        assert_eq!(edit.order, slots(&[3, 1, 2, 0, 4, 5, 6, 7]));
        assert_eq!(edit.carried, None);
        // The D-pad goes around the ring in both directions.
        walk(&mut edit, -4);
        assert_eq!(edit.wheel.lit, Some(7));
        pick(&mut edit);
        pick(&mut edit);
        assert_eq!(edit.order, slots(&[3, 1, 2, 0, 4, 5, 6, 7]));
        let save = Hands {
            save: true,
            ..idle()
        };
        assert_eq!(edit.step(&save), Some(End::Save));
        let cancel = Hands {
            cancel: true,
            ..save
        };
        assert_eq!(edit.step(&cancel), Some(End::Cancel));
    }

    #[test]
    fn a_place_stays_lit_while_the_thumb_goes_to_x() {
        let mut edit = opened(20);
        let push = Hands {
            stick: Vec2::new(1.0, 0.0),
            ..idle()
        };
        for _ in 0..5 {
            edit.step(&push);
        }
        let lit = edit.wheel.lit;
        assert!(lit.is_some());
        // The stick springs back and swings a little to one side.
        for stick in [Vec2::new(0.55, 0.35), Vec2::ZERO] {
            edit.step(&Hands { stick, ..idle() });
        }
        for _ in 0..60 {
            edit.step(&idle());
        }
        assert_eq!(edit.wheel.lit, lit);
        pick(&mut edit);
        assert_eq!(edit.carried, lit);
    }

    #[test]
    fn a_long_ring_turns_and_keeps_what_is_carried() {
        let mut edit = opened(34);
        assert!(edit.now().unwrap().turns && !opened(28).now().unwrap().turns);
        walk(&mut edit, 1);
        pick(&mut edit);
        let turn = Hands { turn: 1, ..idle() };
        for _ in 0..8 {
            edit.step(&turn);
        }
        let to = edit.wheel.lit.unwrap();
        assert_eq!(to, 32);
        pick(&mut edit);
        assert_eq!(edit.order[32], slots(&[0])[0]);
        assert_eq!(edit.order[0], slots(&[32])[0]);
    }

    #[test]
    fn a_place_shows_the_button_of_its_quick_key_or_its_number() {
        let (_, mut pad) = input::options::defaults(input::options::CombatStyle::Classic);
        pad.binds.clear();
        let mut bind = |button, when, bar, slot| {
            let source = Source::Pad(button);
            let action = Action::Slot { bar, slot };
            pad.binds.insert(Binding { source, when }, action);
        };
        let left = Modifiers {
            lt: true,
            ..Modifiers::NONE
        };
        bind(PadButton::LeftBumper, Modifiers::NONE, 0, 3);
        // The fifth quick key of a gamepad is the first one of its second bar.
        bind(PadButton::South, left, 1, 0);
        bind(PadButton::North, left, 0, 1);
        bind(PadButton::DPadUp, Modifiers::NONE, 0, 1);
        let family = Family::SteamDeck;
        let found = tags(Some((&pad, family)), 14);
        let button = |buttons: &[PadButton]| Some(Tag::Buttons(family, buttons.to_vec()));
        assert_eq!(found[0], Some(Tag::Number(1)));
        assert_eq!(found[1], button(&[PadButton::DPadUp]));
        assert_eq!(found[3], button(&[PadButton::LeftBumper]));
        assert_eq!(
            found[4],
            button(&[PadButton::LeftTrigger, PadButton::South])
        );
        assert_eq!(found[11], Some(Tag::Number(12)));
        // The keyboard has 12 quick keys.
        assert_eq!(found[12], None);
        // Without a gamepad there are only numbers.
        assert_eq!(tags(None, 14)[3], Some(Tag::Number(4)));
    }

    #[test]
    fn the_open_wheel_knows_the_button_of_an_ability() {
        let mut game = openhero_state::new_game(false);
        let pad = game.mapper.profiles.get_mut(PAD).unwrap();
        pad.binds.clear();
        let (source, when) = (Source::Pad(PadButton::LeftBumper), Modifiers::NONE);
        let fourth = Action::Slot { bar: 0, slot: 3 };
        pad.binds.insert(Binding { source, when }, fourth);
        game.wheel_places.now = slots(&[10, 20, 30, 40]);
        let shown =
            |game: &crate::Game, number| quick_buttons(game, WheelSlot::Ability(AbilityId(number)));
        game.frame.last_device = input::Device::KeyboardMouse;
        assert_eq!(shown(&game, 40), None);
        game.frame.last_device = input::Device::Gamepad;
        assert_eq!(shown(&game, 40), Some(vec![PadButton::LeftBumper]));
        // The third place's quick key has no button, and the last ability is
        // not on the wheel.
        assert_eq!(shown(&game, 30), None);
        assert_eq!(shown(&game, 50), None);
    }

    /// The game's menus with one gamepad.
    struct Sim {
        app: App,
        pad: Entity,
    }

    impl Sim {
        fn new() -> Self {
            let mut app = App::new();
            let mut game = openhero_state::new_game(false);
            game.flash_hud = true;
            game.menu.gameplay.ability_wheel = true;
            app.insert_resource(game)
                .init_resource::<ButtonInput<KeyCode>>()
                .init_resource::<ButtonInput<MouseButton>>()
                .init_resource::<AccumulatedMouseMotion>()
                .init_resource::<bevy::input::mouse::AccumulatedMouseScroll>()
                .init_resource::<UiScale>()
                .init_resource::<Time<Real>>()
                .add_plugins(super::super::MenuFocusPlugin);
            app.world_mut().spawn((Window::default(), PrimaryWindow));
            let pad = app.world_mut().spawn(Gamepad::default()).id();
            Self { app, pad }
        }

        fn game(&self) -> &crate::Game {
            self.app.world().resource()
        }

        fn is_open(&self) -> bool {
            let open = self.app.world().resource::<WheelEdit>().now().is_some();
            let windows = self.app.world().resource::<MenuWindows>();
            assert_eq!(windows.is_open(WHEEL_EDIT_ID), open);
            assert_eq!(self.game().wheel_places.editing, open);
            open
        }

        /// The right stick is clicked in the open wheel.
        fn ask(&mut self) {
            let mut game = self.app.world_mut().resource_mut::<crate::Game>();
            game.wheel_places.edit_asked = true;
            self.app.update();
        }

        fn press(&mut self, button: GamepadButton) {
            for down in [true, false] {
                let mut pad = self.app.world_mut().get_mut::<Gamepad>(self.pad).unwrap();
                let buttons = pad.digital_mut();
                buttons.clear();
                if down {
                    buttons.press(button);
                } else {
                    buttons.release(button);
                }
                self.app.update();
            }
        }
    }

    #[test]
    fn a_keeps_the_new_order_and_b_does_not() {
        use GamepadButton as B;
        let mut sim = Sim::new();
        let before = ability_wheel::places(sim.game()).1;
        let mut swapped = before.clone();
        swapped.swap(0, 1);
        for (end, kept) in [(B::East, &before), (B::South, &swapped)] {
            sim.ask();
            assert!(sim.is_open());
            // The first step lights the first place.
            for button in [B::DPadRight, B::West, B::DPadRight, B::West] {
                sim.press(button);
                assert!(sim.is_open(), "{button:?}");
            }
            sim.press(end);
            assert!(!sim.is_open());
            assert_eq!(ability_wheel::places(sim.game()).1, *kept);
        }
        assert_eq!(sim.game().wheel_places.layout, swapped);
    }

    #[test]
    fn the_edit_mode_needs_the_wheel() {
        let mut sim = Sim::new();
        let mut game = sim.app.world_mut().resource_mut::<crate::Game>();
        game.menu.gameplay.ability_wheel = false;
        sim.ask();
        assert!(!sim.is_open());
        assert!(!sim.game().wheel_places.edit_asked);
    }
}
