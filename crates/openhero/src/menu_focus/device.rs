//! What the gamepads did this frame, and whether the player used the mouse or
//! a gamepad last.

use bevy::input::gamepad::{Gamepad, GamepadButton};
use bevy::prelude::*;
use openhero_state::{ButtonChanges, pad_button};

use super::MenuFocusSettings;
use super::nav::Dir;

/// How far the mouse has to move, in the mouse's own units, before it takes
/// over from the gamepad.
const MOUSE_DISTANCE: f32 = 12.0;
/// The mouse has to cover that distance without a rest this long, in seconds.
const MOUSE_REST: f32 = 0.3;
/// The right stick's travel that counts as none.
pub(super) const STICK_DEAD: f32 = 0.2;

/// What the player used last.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum MenuDevice {
    #[default]
    Mouse,
    Pad,
}

/// What a button does in a menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    Move(Dir),
    /// A: the left click.
    Accept,
    /// X: the right click.
    Second,
    /// Y: the list of options.
    Options,
    /// B: one step back.
    Back,
    /// LB and RB: -1 is the previous tab and 1 the next.
    Tab(i32),
    /// LT and RT: the same for pages.
    Page(i32),
    Start,
    /// A click of the right stick.
    FreePointer,
}

impl Role {
    pub(crate) fn of(button: GamepadButton, swap_a_and_b: bool) -> Option<Role> {
        use GamepadButton as B;
        Some(match button {
            B::DPadUp => Role::Move(Dir::Up),
            B::DPadDown => Role::Move(Dir::Down),
            B::DPadLeft => Role::Move(Dir::Left),
            B::DPadRight => Role::Move(Dir::Right),
            B::South if swap_a_and_b => Role::Back,
            B::East if swap_a_and_b => Role::Accept,
            B::South => Role::Accept,
            B::East => Role::Back,
            B::West => Role::Second,
            B::North => Role::Options,
            B::LeftTrigger => Role::Tab(-1),
            B::RightTrigger => Role::Tab(1),
            B::LeftTrigger2 => Role::Page(-1),
            B::RightTrigger2 => Role::Page(1),
            B::Start => Role::Start,
            B::RightThumb => Role::FreePointer,
            _ => return None,
        })
    }
}

/// What the buttons of the ring of windows did this frame. The player chooses
/// them ([`MenuFocusSettings::ring_buttons`]).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct RingButtons {
    /// One that has no role in menus went down, and opens the ring at once.
    pub pressed: bool,
    /// One that has no role in menus and opens the ring when it is held went
    /// down.
    pub began: bool,
    /// Such a button came up.
    pub ended: bool,
}

/// What the gamepads did this frame. All connected gamepads count as one.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct MenuPad {
    pub pressed: Vec<Role>,
    pub released: Vec<Role>,
    pub held: Vec<Role>,
    pub ring: RingButtons,
    /// The right stick, up positive, without its dead zone.
    pub stick: Vec2,
    /// Any button went down, also one that has no use in menus.
    pub used: bool,
}

impl MenuPad {
    pub(super) fn read<'a>(
        pads: impl IntoIterator<Item = &'a Gamepad>,
        settings: &MenuFocusSettings,
    ) -> Self {
        let pads: Vec<&Gamepad> = pads.into_iter().collect();
        let role = |b: &GamepadButton| Role::of(*b, settings.swap_a_and_b);
        // How a button without a role opens the ring.
        let ring = |b: &GamepadButton| settings.ring_on(pad_button(*b)?);
        let changes = ButtonChanges::read(pads.iter().copied());
        let mut out = Self::default();
        for b in &changes.down {
            match role(b) {
                Some(role) => out.pressed.push(role),
                None => {
                    out.ring.pressed |= ring(b) == Some(false);
                    out.ring.began |= ring(b) == Some(true);
                }
            }
        }
        for b in &changes.up {
            match role(b) {
                Some(role) => out.released.push(role),
                None => out.ring.ended |= ring(b) == Some(true),
            }
        }
        for pad in pads {
            let buttons = pad.digital();
            out.used |= buttons.get_just_pressed().next().is_some();
            out.held.extend(buttons.get_pressed().filter_map(role));
            let stick = pad.right_stick();
            if stick.length() > STICK_DEAD && stick.length() > out.stick.length() {
                out.stick = stick;
            }
        }
        out
    }

    pub(super) fn has(&self, role: Role) -> bool {
        self.pressed.contains(&role)
    }

    /// The direction pressed this frame.
    pub(super) fn direction(&self) -> Option<Dir> {
        Dir::ALL.into_iter().find(|d| self.has(Role::Move(*d)))
    }
}

/// Follows which device the player uses.
#[derive(Debug, Clone, Default)]
pub(crate) struct DeviceSwitch {
    pub device: MenuDevice,
    travelled: f32,
    rested: f32,
}

impl DeviceSwitch {
    /// `clicked` covers the mouse's buttons and its wheel.
    pub(crate) fn step(&mut self, moved: Vec2, clicked: bool, pad: bool, seconds: f32) {
        if pad {
            (self.device, self.travelled) = (MenuDevice::Pad, 0.0);
            return;
        }
        if moved == Vec2::ZERO {
            self.rested += seconds;
            if self.rested >= MOUSE_REST {
                self.travelled = 0.0;
            }
        } else {
            self.rested = 0.0;
            self.travelled += moved.length();
        }
        if clicked || self.travelled >= MOUSE_DISTANCE {
            (self.device, self.travelled) = (MenuDevice::Mouse, 0.0);
        }
    }
}

/// What the Start button did, or a button of the ring of windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StartPress {
    Tap,
    /// Given once, while the button is still down.
    Hold,
}

/// Tells a tap of the Start button from a hold, and does the same for the
/// buttons of the ring of windows.
#[derive(Debug, Clone, Default)]
pub(super) struct StartButton {
    held: Option<f32>,
    /// The press already gave the focus back, or the button has no use for a
    /// tap, so its tap does nothing more.
    used: bool,
}

impl StartButton {
    pub(super) fn begin(&mut self, used: bool) {
        (self.held, self.used) = (Some(0.0), used);
    }

    pub(super) fn stop(&mut self) {
        self.held = None;
    }

    pub(super) fn step(
        &mut self,
        released: bool,
        seconds: f32,
        hold_time: f32,
    ) -> Option<StartPress> {
        let held = self.held.as_mut()?;
        *held += seconds;
        if *held >= hold_time {
            self.held = None;
            return Some(StartPress::Hold);
        }
        if released {
            self.held = None;
            return (!self.used).then_some(StartPress::Tap);
        }
        None
    }
}
