//! Who gets the gamepad: the game, an OpenHero menu, or one of the screens
//! that read the gamepad with their own code.
//!
//! `menu_focus` says each frame whether a menu has the gamepad
//! ([`MenuPadGate::owns_pad`]). `combat_input::read_input` then asks the gate
//! once a frame what the gamepad did, and gets an answer that is safe to use.
//! A press belongs to exactly one reader. A button that is down when the game
//! gets the gamepad back means nothing to the game until it was let go, so
//! the press that closes a window never uses an ability.

use bevy::prelude::*;
use input::{Modifiers, PadButton};
use std::collections::HashSet;
use viewer::Game;

/// How long a gamepad button has to be held for the ring of windows, in
/// seconds. A shorter press is a tap.
pub const START_HOLD_SECONDS: f32 = input::HOLD_SECONDS;

/// Trigger travel below which a trigger counts as let go. It is lower than
/// the travel that starts an action, so a trigger that is let go slowly does
/// not start one.
const TRIGGER_UP: f32 = 0.25;

/// Trigger travel that counts as held for a chord.
const TRIGGER_HELD: f32 = 0.5;

/// The name that the key bindings have for a gamepad's button.
pub fn pad_button(button: GamepadButton) -> Option<PadButton> {
    let found = BUTTONS.iter().find(|(bevy, _)| *bevy == button);
    found.map(|(_, name)| *name)
}

/// Every button of a gamepad. The bumpers come first, so a bumper pressed in
/// the same frame as another button already makes the chord.
const BUTTONS: [(GamepadButton, PadButton); 16] = [
    (GamepadButton::LeftTrigger, PadButton::LeftBumper),
    (GamepadButton::RightTrigger, PadButton::RightBumper),
    (GamepadButton::LeftTrigger2, PadButton::LeftTrigger),
    (GamepadButton::RightTrigger2, PadButton::RightTrigger),
    (GamepadButton::South, PadButton::South),
    (GamepadButton::East, PadButton::East),
    (GamepadButton::West, PadButton::West),
    (GamepadButton::North, PadButton::North),
    (GamepadButton::Select, PadButton::Select),
    (GamepadButton::Start, PadButton::Start),
    (GamepadButton::LeftThumb, PadButton::LeftStick),
    (GamepadButton::RightThumb, PadButton::RightStick),
    (GamepadButton::DPadUp, PadButton::DPadUp),
    (GamepadButton::DPadDown, PadButton::DPadDown),
    (GamepadButton::DPadLeft, PadButton::DPadLeft),
    (GamepadButton::DPadRight, PadButton::DPadRight),
];

/// Whether this button is down on the gamepad itself. The answer does not
/// depend on who has the gamepad now.
pub fn pad_button_is_down(pad: &Gamepad, name: PadButton) -> bool {
    BUTTONS
        .iter()
        .find(|(_, n)| *n == name)
        .is_some_and(|(button, _)| {
            pad.pressed(*button) || travel_of(pad, *button, name) > TRIGGER_UP
        })
}

/// How far a trigger is pulled. Every other button has no travel.
fn travel_of(pad: &Gamepad, button: GamepadButton, name: PadButton) -> f32 {
    match name {
        PadButton::LeftTrigger | PadButton::RightTrigger => pad.get(button).unwrap_or(0.0),
        _ => 0.0,
    }
}

/// A screen that reads the gamepad with its own code. `menu_focus` leaves
/// the gamepad alone while there is one ([`pad_screen`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PadScreen {
    /// The older character creator.
    Creator,
    /// The older options screen, also while it waits for a new binding.
    Options,
    /// A conversation.
    Conversation,
}

/// The screen that reads the gamepad with its own code now. It follows the
/// order in which `read_input` asks. The Preferences window goes before a
/// conversation, and belongs to `menu_focus`.
///
/// Two more readers are not in [`Game`], because only the `openhero` crate
/// knows them: the Lightsaber Workbench, and the Preferences window while it
/// waits for a new binding.
pub fn pad_screen(g: &Game) -> Option<PadScreen> {
    if g.creating {
        Some(PadScreen::Creator)
    } else if g.menu.open {
        Some(PadScreen::Options)
    } else if g.talk.is_some() && !g.flash_prefs_open {
        Some(PadScreen::Conversation)
    } else {
        None
    }
}

/// The buttons that went down or up this frame. All connected gamepads count
/// as one, so a button that one of them holds cannot go down again on another.
/// Steam shows the game a gamepad of its own in place of the player's, and
/// where the player's still reports as well, each press arrives twice.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ButtonChanges {
    pub down: Vec<GamepadButton>,
    pub up: Vec<GamepadButton>,
}

impl ButtonChanges {
    pub fn read<'a>(pads: impl IntoIterator<Item = &'a Gamepad>) -> Self {
        let pads: Vec<_> = pads.into_iter().map(Gamepad::digital).collect();
        let mut out = Self::default();
        for (n, buttons) in pads.iter().enumerate() {
            let others = || pads.iter().enumerate().filter(move |(m, _)| *m != n);
            for b in buttons.get_just_pressed() {
                let held = |(_, other): (_, &&ButtonInput<GamepadButton>)| {
                    !other.just_pressed(*b) && (other.pressed(*b) || other.just_released(*b))
                };
                if !out.down.contains(b) && !others().any(held) {
                    out.down.push(*b);
                }
            }
            for b in buttons.get_just_released() {
                if !out.up.contains(b) && !others().any(|(_, other)| other.pressed(*b)) {
                    out.up.push(*b);
                }
            }
        }
        out
    }
}

/// Decides which gamepad input reaches the game.
#[derive(Resource, Default)]
pub struct MenuPadGate {
    /// A menu has the gamepad. `menu_focus` sets it each frame before
    /// `read_input` runs. The left stick still moves the character.
    pub owns_pad: bool,
    /// `owns_pad` in the frame before.
    owned: bool,
    /// Menus had this frame's presses.
    menus: bool,
    /// Buttons that mean nothing to the game until they are let go.
    blocked: HashSet<(Entity, PadButton)>,
    /// Buttons that are down for the game.
    given: HashSet<PadButton>,
}

/// What the gamepads did this frame. All connected gamepads count as one.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PadFrame {
    /// The game's buttons that went down (`true`) or up, in order. The
    /// triggers are not here, because the game reads their travel.
    pub changes: Vec<(PadButton, bool)>,
    /// The left stick, up positive. Menus never take it.
    pub left_stick: Vec2,
    /// The right stick, up positive. It is centred while the game does not
    /// have the gamepad.
    pub right_stick: Vec2,
    /// The travel of the left and the right trigger, for the game.
    pub triggers: [f32; 2],
    /// The game lost the gamepad while a button was down. Everything the
    /// gamepad held has to be let go, and nothing may come of it.
    pub lost: bool,
    /// The presses for a screen that reads the gamepad with its own code. It
    /// is empty while the game or a menu has the gamepad.
    pub screen: Vec<PadButton>,
    /// The bumpers and triggers held now, for binding a chord.
    pub held: Modifiers,
    /// A menu has the gamepad and the player used it.
    pub menu_used: bool,
}

impl MenuPadGate {
    /// What the gamepads did this frame. `game` says whether the game itself
    /// reads them, and not one of the screens above it. Call it exactly once
    /// a frame, after `owns_pad` is set.
    pub fn read<'a>(
        &mut self,
        pads: impl IntoIterator<Item = (Entity, &'a Gamepad)>,
        game: bool,
    ) -> PadFrame {
        // The frame in which a menu gives the gamepad back still belongs to
        // the menu, because its press can be the one that closed the window.
        let owned = std::mem::replace(&mut self.owned, self.owns_pad);
        self.menus = self.owns_pad || owned;
        let game = game && !self.menus;
        let pads: Vec<(Entity, &Gamepad)> = pads.into_iter().collect();
        let presses = ButtonChanges::read(pads.iter().map(|(_, pad)| *pad)).down;

        let mut out = PadFrame::default();
        let mut connected = HashSet::new();
        let mut down_now = HashSet::new();
        // Pressed for the game this frame, even if it is up again already.
        let mut pressed = HashSet::new();
        // Let go and pressed again since the last frame.
        let mut again = HashSet::new();
        for (id, pad) in pads {
            connected.insert(id);
            for (button, name) in BUTTONS {
                let travel = travel_of(pad, button, name);
                let down = pad.pressed(button) || travel > TRIGGER_UP;
                let (went_down, went_up) = (pad.just_pressed(button), pad.just_released(button));
                match name {
                    PadButton::LeftTrigger => out.held.lt |= travel > TRIGGER_HELD,
                    PadButton::RightTrigger => out.held.rt |= travel > TRIGGER_HELD,
                    PadButton::LeftBumper => out.held.lb |= down,
                    PadButton::RightBumper => out.held.rb |= down,
                    _ => {}
                }
                if !down || went_up {
                    self.blocked.remove(&(id, name));
                }
                if !game {
                    if down {
                        self.blocked.insert((id, name));
                    }
                    if went_down && self.menus {
                        out.menu_used = true;
                    } else if presses.contains(&button) && !out.screen.contains(&name) {
                        out.screen.push(name);
                    }
                    continue;
                }
                if self.blocked.contains(&(id, name)) {
                    continue;
                }
                if down {
                    down_now.insert(name);
                }
                if went_down {
                    pressed.insert(name);
                    if went_up && down {
                        again.insert(name);
                    }
                }
                match name {
                    PadButton::LeftTrigger => out.triggers[0] = out.triggers[0].max(travel),
                    PadButton::RightTrigger => out.triggers[1] = out.triggers[1].max(travel),
                    _ => {}
                }
            }
            let (left, right) = (pad.left_stick(), pad.right_stick());
            // The stick that is tilted furthest counts.
            if left.length_squared() > out.left_stick.length_squared() {
                out.left_stick = left;
            }
            if game && right.length_squared() > out.right_stick.length_squared() {
                out.right_stick = right;
            }
        }
        self.blocked.retain(|(id, _)| connected.contains(id));

        if !game {
            out.lost = !self.given.is_empty();
            self.given.clear();
            return out;
        }
        let (mut first_up, mut went_down, mut went_up) = (vec![], vec![], vec![]);
        for (_, name) in BUTTONS {
            if matches!(name, PadButton::LeftTrigger | PadButton::RightTrigger) {
                continue;
            }
            let (was, is) = (self.given.contains(&name), down_now.contains(&name));
            match (was, is) {
                (true, true) if again.contains(&name) => {
                    first_up.push((name, false));
                    went_down.push((name, true));
                }
                (true, false) => went_up.push((name, false)),
                (false, true) => went_down.push((name, true)),
                // A tap shorter than one frame.
                (false, false) if pressed.contains(&name) => {
                    went_down.push((name, true));
                    went_up.push((name, false));
                }
                _ => {}
            }
        }
        out.changes = [first_up, went_down, went_up].concat();
        self.given = down_now;
        out
    }

    /// Whether menus had the presses of the last [`MenuPadGate::read`]. A
    /// screen that reads the gamepad itself and runs after `read_input` has to
    /// ignore this frame's presses then, or one press would act twice.
    pub fn menus_had_presses(&self) -> bool {
        self.menus
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use GamepadButton as B;
    use PadButton as P;
    use bevy::input::gamepad::GamepadInput;

    const PAD: Entity = Entity::from_raw_u32(1).unwrap();

    /// A gamepad and the gate, one frame at a time.
    #[derive(Default)]
    struct Test {
        pad: Gamepad,
        gate: MenuPadGate,
    }

    impl Test {
        /// The next frame: the buttons that go down in it, and those that go
        /// up.
        fn step(&mut self, down: &[GamepadButton], up: &[GamepadButton], game: bool) -> PadFrame {
            let buttons = self.pad.digital_mut();
            buttons.clear();
            for b in down {
                buttons.press(*b);
            }
            for b in up {
                buttons.release(*b);
            }
            self.gate.read([(PAD, &self.pad)], game)
        }

        fn menu(&mut self, owns: bool) -> &mut Self {
            self.gate.owns_pad = owns;
            self
        }

        fn analog(&mut self, input: impl Into<GamepadInput>, value: f32) {
            self.pad.analog_mut().set(input.into(), value);
        }
    }

    #[test]
    fn the_game_gets_presses_and_releases() {
        let mut t = Test::default();
        assert_eq!(t.step(&[B::South], &[], true).changes, [(P::South, true)]);
        assert!(t.step(&[], &[], true).changes.is_empty());
        assert_eq!(t.step(&[], &[B::South], true).changes, [(P::South, false)]);
        // A tap inside one frame, and a bumper that makes a chord in it.
        assert_eq!(
            t.step(&[B::West, B::LeftTrigger], &[B::West], true).changes,
            [(P::LeftBumper, true), (P::West, true), (P::West, false)]
        );
    }

    #[test]
    fn nothing_but_the_left_stick_passes_a_menu() {
        let mut t = Test::default();
        t.analog(GamepadAxis::LeftStickY, 0.8);
        t.analog(GamepadAxis::RightStickX, 0.9);
        t.analog(B::RightTrigger2, 1.0);
        for (button, _) in BUTTONS {
            let frame = t.menu(true).step(&[button], &[], true);
            assert!(frame.changes.is_empty() && frame.screen.is_empty());
            assert_eq!((frame.right_stick, frame.triggers), (Vec2::ZERO, [0.0; 2]));
            assert_eq!(frame.left_stick, Vec2::new(0.0, 0.8));
            assert!(frame.menu_used && t.gate.menus_had_presses());
        }
        // Everything is still down when the menu closes, and stays blocked.
        for _ in 0..3 {
            let frame = t.menu(false).step(&[], &[], true);
            assert!(frame.changes.is_empty());
            assert_eq!(frame.triggers, [0.0; 2]);
        }
        assert_eq!(t.step(&[], &[], true).right_stick, Vec2::new(0.9, 0.0));
        // A button means something again after it was let go.
        assert!(t.step(&[], &[B::East], true).changes.is_empty());
        assert_eq!(t.step(&[B::East], &[], true).changes, [(P::East, true)]);
    }

    #[test]
    fn the_press_that_closes_a_window_never_reaches_the_game() {
        // The menu gives the gamepad back a frame after the press, or already
        // in the same frame, or the press was shorter than a frame.
        for same_frame in [false, true] {
            for tap in [false, true] {
                let mut t = Test::default();
                t.menu(true).step(&[], &[], true);
                let up: &[GamepadButton] = if tap { &[B::East] } else { &[] };
                let closing = t.menu(!same_frame).step(&[B::East], up, true);
                assert!(closing.changes.is_empty() && closing.screen.is_empty());
                assert!(t.menu(false).step(&[], &[], true).changes.is_empty());
                assert!(t.step(&[], &[B::East], true).changes.is_empty());
                assert_eq!(t.step(&[B::East], &[], true).changes, [(P::East, true)]);
            }
        }
    }

    #[test]
    fn a_screen_gets_its_presses_and_the_closing_one_stays_there() {
        let mut t = Test::default();
        let frame = t.step(&[B::Start, B::RightTrigger2], &[], false);
        assert_eq!(frame.screen, [P::RightTrigger, P::Start]);
        assert!(frame.changes.is_empty() && !frame.menu_used);
        // The conversation is over, and Start is still down.
        assert!(t.step(&[], &[], true).changes.is_empty());
        assert!(t.step(&[], &[B::Start], true).changes.is_empty());
        // A menu above the screen has the presses instead.
        assert!(t.menu(true).step(&[B::Start], &[], false).screen.is_empty());
        assert!(t.gate.menus_had_presses());
    }

    #[test]
    fn a_held_trigger_neither_sticks_nor_fires_around_a_menu() {
        let mut t = Test::default();
        t.analog(B::LeftTrigger2, 1.0);
        let frame = t.step(&[], &[], true);
        assert_eq!((frame.triggers, frame.lost), ([1.0, 0.0], false));
        let frame = t.menu(true).step(&[], &[], true);
        assert_eq!((frame.triggers, frame.lost), ([0.0; 2], true));
        assert!(!t.step(&[], &[], true).lost, "it is lost once");
        // Held on past the end of the menu, and let go slowly.
        t.menu(false);
        for travel in [1.0, 0.6, 0.45, 0.6, 0.2] {
            t.analog(B::LeftTrigger2, travel);
            assert!(t.step(&[], &[], true).triggers[0] <= TRIGGER_UP);
        }
        t.analog(B::LeftTrigger2, 0.9);
        assert_eq!(t.step(&[], &[], true).triggers, [0.9, 0.0]);
    }

    #[test]
    fn a_button_is_down_no_matter_who_has_the_gamepad() {
        let mut t = Test::default();
        t.menu(true).step(&[B::Select], &[], true);
        assert!(pad_button_is_down(&t.pad, P::Select));
        assert!(!pad_button_is_down(&t.pad, P::Start));
        t.step(&[], &[B::Select], true);
        assert!(!pad_button_is_down(&t.pad, P::Select));
        // A trigger counts by its travel.
        for (travel, down) in [(1.0, true), (0.3, true), (0.2, false)] {
            t.analog(B::LeftTrigger2, travel);
            assert_eq!(pad_button_is_down(&t.pad, P::LeftTrigger), down);
        }
    }

    #[test]
    fn a_gamepad_that_goes_away_lets_go() {
        let mut t = Test::default();
        t.step(&[B::North], &[], true);
        let gone = t.gate.read(std::iter::empty(), true);
        assert_eq!(gone.changes, [(P::North, false)]);
        t.menu(true).step(&[], &[], true);
        assert!(!t.gate.blocked.is_empty());
        t.gate.read(std::iter::empty(), true);
        assert!(t.gate.blocked.is_empty());
    }

    #[test]
    fn only_screens_with_their_own_code_keep_the_menus_away() {
        let mut g = crate::new_game(false);
        g.flash_prefs_open = true;
        assert_eq!(pad_screen(&g), None);
        g.menu.open = true;
        assert_eq!(pad_screen(&g), Some(PadScreen::Options));
        g.creating = true;
        assert_eq!(pad_screen(&g), Some(PadScreen::Creator));
    }
}
