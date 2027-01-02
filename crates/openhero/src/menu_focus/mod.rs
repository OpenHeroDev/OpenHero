//! The shared menu focus: how a gamepad uses OpenHero's windows.
//!
//! This is the only place that reads the gamepad for menus. It knows which
//! windows are open, which part of them has the focus, and where the shared
//! pointer is. Windows tell it which parts can have the focus, and read the
//! pointer in place of the mouse. Their own rules stay where they are.
//!
//! # What a frame does
//!
//! | Schedule | Order | What runs |
//! | --- | --- | --- |
//! | `PreUpdate` | after `InputSystems` | [`MenuFocusSet::Read`]: the window list, the targets, the focus and the pointer, `MenuPadGate::owns_pad`, closing windows |
//! | `PreUpdate` | after `Read` | `flash::input::pointer`, which hands the pointer to the movie |
//! | `PreUpdate` | after `Read` | `UiSystems::Focus`, Bevy's own mouse check |
//! | `PreUpdate` | after `UiSystems::Focus` | [`MenuFocusSet::Apply`]: the `Interaction` of the buttons |
//! | `Update` | | `read_input`, then the windows in `FlashSet`. They read the pointer, the messages and `Changed<Interaction>` of the same frame |
//! | `PostUpdate` | | Bevy's layout, which the next frame's targets come from |
//!
//! The focus moves, the pointer follows and a button is pressed in one frame,
//! so a press never meets the hover of the frame before.
//!
//! # A window with Bevy buttons
//!
//! Give each button a [`MenuTarget`] when it is spawned. Nothing else changes,
//! because this module sets the button's `Interaction`. A press arrives once
//! in a `Changed<Interaction>` query, as a mouse click does.
//!
//! ```ignore
//! use crate::menu_focus::{MenuTarget, TargetId};
//!
//! parent.spawn((
//!     Button,
//!     SaveModalBtn::Load(slot.id.clone()),
//!     MenuTarget::new(LOAD_GAME_ID, TargetId::of("slots", &slot.id))
//!         .in_list("slots")
//!         .click("Load"),
//! ));
//! ```
//!
//! # A window with its own mouse code
//!
//! Its parts get the same component, without an `Interaction`. The window
//! then asks [`MenuHand`] or [`MenuPointer`] instead of the mouse. Each
//! function has the name and the units of what it replaces.
//!
//! ```ignore
//! // The parts, in the drawing code:
//! root.spawn((
//!     Part(win, act),
//!     MenuTarget::new(win.id(), TargetId::of("offers", item_id))
//!         .in_list("offers")
//!         .second("Buy")
//!         .drag(),
//! ));
//!
//! // The hands, where `hand` is a `MenuHand` parameter:
//! let cursor = hand.cursor_physical(); // window.physical_cursor_position()
//! let part = hand.cursor_logical(); // window.cursor_position()
//! if hand.just_pressed(MouseButton::Left) { /* as before */ }
//! if !hand.pressed(MouseButton::Left) { /* as before */ }
//! let notches = hand.scroll().delta.y; // wheel.delta.y
//! ```
//!
//! A system that already has the maximum number of parameters can replace its
//! `Res<ButtonInput<MouseButton>>` and its wheel by the one `MenuHand`, or
//! take `Res<MenuPointer>` and pass the mouse to it:
//! `pointer.just_pressed(&mouse, MouseButton::Left)`.
//!
//! # Units
//!
//! Rectangles and places are in physical pixels everywhere in this module.
//! Only [`MenuHand::cursor_logical`] and [`MenuPointer::cursor_logical`] give
//! logical pixels. Both come from the same place, divided by the window's
//! scale factor. `UiScale` is in neither, as with the real mouse.
//!
//! # Rules for targets
//!
//! - The [`TargetId`] comes from the content. A slot of a fixed grid uses its
//!   number, so the focus stays on the slot after a sale. A row of a list uses
//!   the item's own id.
//! - The search stays inside a list first, so give every grid and column its
//!   own list name.
//! - A list that draws only its visible rows also needs a [`MenuList`]. At its
//!   edge the window gets a [`MenuScroll`] with [`ScrollBy::Row`], and the
//!   focus moves on as soon as the new row is there.
//! - A list whose hidden rows exist as clipped nodes gets
//!   [`ScrollBy::IntoView`] with the distance to move.
//! - A window with tabs sets [`WindowTraits::page`] in the same system that
//!   draws the tab. The focus then remembers its place on every tab.
//! - A drop-down list or a question inside a window is a window of its own.
//!   Report it with [`MenuWindows::open`] and [`Layer::List`] or
//!   [`Layer::Question`], and give its entries that window's name. The focus
//!   goes into it, B closes it first, and the focus then goes back.
//! - Dragging needs no code. The left button stays down while the pointer
//!   jumps from target to target, as if the mouse had moved. When B cancels a
//!   drag, the button comes up where the drag began.
//!
//! # Closing
//!
//! B asks the window with the focus to close. This module closes the windows
//! that the Escape key can close, in the same way as that key. Any other
//! window ([`Closer::Window`]) gets [`MenuAct::Close`] and closes itself.
//!
//! # Who has the gamepad
//!
//! The menus have it while a window is open. The left stick always stays with
//! the game. When combat starts, the gamepad goes back to the game, except
//! while a question or the defeat window is on top. Start or a newly opened
//! window ends that. The menus also stand back while a conversation, an older
//! screen, the Lightsaber Workbench or the capture of a key binding reads the
//! gamepad.
//!
//! # The other files of this folder
//!
//! Each of these has a plugin that [`MenuFocusPlugin`] adds.
//!
//! - `flash.rs` connects SWTOR's movie.
//! - `galaxy_map.rs` connects OpenHero's galaxy map.
//! - `keyboard.rs` is the on-screen keyboard, which opens for
//!   [`MenuAct::EditText`].
//! - `hints.rs` draws the marker around the target, the hint bar and the
//!   shared list for [`MenuAct::Options`].
//! - `symbols.rs` draws the buttons of the gamepad in use.
//! - `steam_pads.rs` knows the real gamepads behind Steam.
//! - `ring.rs` is the ring of windows.
//! - `free_pointer.rs` is the pointer that the right stick moves.

mod device;
mod drive;
#[cfg(feature = "flash_hud")]
mod flash;
#[cfg(feature = "flash_hud")]
mod free_pointer;
#[cfg(feature = "flash_hud")]
mod galaxy_map;
#[cfg(feature = "flash_hud")]
mod hints;
#[cfg(feature = "flash_hud")]
mod keyboard;
mod nav;
mod pointer;
#[cfg(feature = "flash_hud")]
mod ring;
#[cfg(feature = "flash_hud")]
mod steam_pads;
#[cfg(feature = "flash_hud")]
pub(crate) mod symbols;
mod targets;
#[cfg(test)]
mod tests;
pub(crate) mod wheel_edit;
mod windows;

use bevy::input::InputSystems;
use bevy::input::gamepad::Gamepad;
use bevy::input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll};
use bevy::prelude::*;
use bevy::ui::UiSystems;
use input::options::WindowRingStyle;
use input::{Modifiers, PadButton, RingButton};
use openhero_state::MenuPadGate;

pub(crate) use device::{DeviceSwitch, MenuDevice};
pub(crate) use drive::MenuFocus;
#[cfg(feature = "flash_hud")]
pub(crate) use flash::movie_window_id;
pub(crate) use nav::Dir;
pub(crate) use pointer::{Edge, MenuHand, MenuPointer};
#[cfg(test)]
pub(crate) use targets::Marks;
pub(crate) use targets::{
    Actions, Axis, Label, LiveTarget, MenuList, MenuTarget, MenuTargets, Name, Neighbour, Reported,
    TargetId, TargetKey, WindowTraits,
};
pub(crate) use windows::{
    Closer, Layer, MenuContext, MenuWindows, OpenWindow, Reader, WindowId, ids,
};

/// The player's choices for menus on a gamepad.
#[derive(Resource, Debug, Clone, PartialEq)]
pub(crate) struct MenuFocusSettings {
    /// Off leaves the gamepad to the game while windows are open.
    pub enabled: bool,
    /// How long a direction is held before it repeats, in seconds.
    pub repeat_delay: f32,
    /// How many moves a held direction makes in a second.
    pub repeat_speed: f32,
    /// How far the free pointer goes in a second with the stick fully
    /// tilted, as a part of the screen's height.
    pub free_pointer_speed: f32,
    pub symbols: Symbols,
    /// The right face button clicks and the lower one goes back.
    pub swap_a_and_b: bool,
    pub hint_bar: bool,
    /// The hint bar is there in conversations too.
    pub conversation_hints: bool,
    /// The buttons that open the ring of windows, from the player's key
    /// bindings ([`input::Profile::ring_buttons`]).
    pub ring_buttons: Vec<RingButton>,
    pub window_ring: WindowRingStyle,
    /// How long a button is held until it does what its hold is bound to, in
    /// seconds.
    pub hold_time: f32,
}

impl MenuFocusSettings {
    /// Whether this button alone opens the ring of windows, and then whether
    /// it has to be held for it.
    fn ring_on(&self, button: PadButton) -> Option<bool> {
        let plain = |r: &&RingButton| r.button == button && r.when == Modifiers::NONE;
        self.ring_buttons.iter().find(plain).map(|r| r.hold)
    }
}

impl Default for MenuFocusSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            repeat_delay: 0.3,
            repeat_speed: 10.0,
            free_pointer_speed: 0.8,
            symbols: Symbols::Automatic,
            swap_a_and_b: false,
            hint_bar: true,
            conversation_hints: true,
            window_ring: WindowRingStyle::StayOpen,
            hold_time: input::HOLD_SECONDS,
            ring_buttons: vec![RingButton {
                button: PadButton::Start,
                when: Modifiers::NONE,
                hold: true,
            }],
        }
    }
}

/// Whose button symbols the hints show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Symbols {
    /// Those of the gamepad in use.
    #[default]
    Automatic,
    Xbox,
    PlayStation,
    Nintendo,
    SteamDeck,
}

/// A button press for the window with the focus. A is not here, because it
/// arrives as a click of the pointer. X is only here if the window wants it.
#[derive(Message, Debug, Clone, PartialEq)]
pub(crate) struct MenuPress {
    /// The window with the focus, or the one that should close.
    pub window: Option<WindowId>,
    pub target: Option<TargetId>,
    pub act: MenuAct,
}

impl MenuPress {
    pub(crate) fn is_for(&self, window: &str) -> bool {
        self.window.as_ref().is_some_and(|w| *w == *window)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MenuAct {
    /// Y on a target that has options. With `own`, the window shows them
    /// itself. Otherwise the shared list opens.
    Options { own: bool },
    /// B on a target that has the mark `own_cancel`.
    TargetCancel,
    /// B while a text field has the keys.
    LeaveText,
    /// A was let go on a text field. The field has already had its click.
    EditText,
    /// The window should close. Only windows with [`Closer::Window`] get it.
    Close,
    /// LB (-1) or RB (1).
    Tab(i32),
    /// LT (-1) or RT (1).
    Page(i32),
    /// The D-pad on a slider or a value.
    Adjust(Dir),
    /// X in a window with [`WindowTraits::second`].
    Second,
    /// A click of the right stick.
    FreePointer,
    /// A button of the ring of windows was held or pressed.
    Ring,
}

/// Asks a window to scroll one of its lists.
#[derive(Message, Debug, Clone, PartialEq)]
pub(crate) struct MenuScroll {
    pub window: WindowId,
    pub by: ScrollBy,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ScrollBy {
    /// The focused target is cut off. Its content has to move by this many
    /// physical pixels. A positive `y` moves the content down, which lowers
    /// the scroll position.
    IntoView { target: TargetId, by: Vec2 },
    /// The focus is at the last row shown and the list goes on.
    Row { list: Name, dir: Dir },
}

/// The two places of this module's systems in `PreUpdate`.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum MenuFocusSet {
    /// Between the devices and everything that looks at the pointer.
    Read,
    /// After Bevy's own mouse check.
    Apply,
}

/// The shared menu focus. It works without a game and without the SWTOR HUD,
/// as in the launcher.
pub(crate) struct MenuFocusPlugin;

impl Plugin for MenuFocusPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<MenuFocusSettings>()
            .init_resource::<MenuFocus>()
            .init_resource::<MenuPointer>()
            .init_resource::<MenuTargets>()
            .init_resource::<MenuWindows>()
            .init_resource::<MenuContext>()
            .init_resource::<MenuPadGate>()
            .init_resource::<windows::Closing>()
            .init_resource::<pointer::KeptInteractions>()
            .add_message::<MenuPress>()
            .add_message::<MenuScroll>()
            .configure_sets(
                PreUpdate,
                (
                    MenuFocusSet::Read
                        .after(InputSystems)
                        .before(UiSystems::Focus),
                    MenuFocusSet::Apply.after(UiSystems::Focus),
                ),
            )
            .add_systems(
                PreUpdate,
                (
                    windows::collect,
                    targets::collect,
                    drive_focus,
                    close_windows,
                    pointer::keep_interactions,
                )
                    .chain()
                    .in_set(MenuFocusSet::Read),
            )
            .add_systems(
                PreUpdate,
                pointer::set_interactions.in_set(MenuFocusSet::Apply),
            );
        #[cfg(feature = "flash_hud")]
        app.add_plugins((
            flash::MovieMenusPlugin,
            galaxy_map::GalaxyMapPadPlugin,
            symbols::SymbolsPlugin,
            hints::HintsPlugin,
            ring::RingPlugin,
            wheel_edit::WheelEditPlugin,
            free_pointer::FreePointerPlugin,
            keyboard::KeyboardPlugin,
        ));
    }
}

/// The real mouse this frame.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct RealMouse<'w> {
    motion: Res<'w, AccumulatedMouseMotion>,
    wheel: Res<'w, AccumulatedMouseScroll>,
    buttons: Res<'w, ButtonInput<MouseButton>>,
}

impl RealMouse<'_> {
    /// How far it moved, in its own units.
    pub(crate) fn moved(&self) -> Vec2 {
        self.motion.delta
    }

    /// Whether a button went down or the wheel turned.
    pub(crate) fn clicked(&self) -> bool {
        self.buttons.get_just_pressed().next().is_some() || self.wheel.delta != Vec2::ZERO
    }
}

/// Everything the menus know about the windows.
#[derive(bevy::ecs::system::SystemParam)]
struct Known<'w> {
    windows: Res<'w, MenuWindows>,
    targets: Res<'w, MenuTargets>,
    context: Res<'w, MenuContext>,
    settings: Res<'w, MenuFocusSettings>,
}

#[allow(clippy::too_many_arguments)]
fn drive_focus(
    known: Known,
    mouse: RealMouse,
    pads: Query<&Gamepad>,
    time: Res<Time<Real>>,
    mut focus: ResMut<MenuFocus>,
    mut pointer: ResMut<MenuPointer>,
    mut gate: ResMut<MenuPadGate>,
    mut closing: ResMut<windows::Closing>,
    mut presses: MessageWriter<MenuPress>,
    mut scrolls: MessageWriter<MenuScroll>,
) {
    let pad = device::MenuPad::read(pads, &known.settings);
    let frame = drive::Frame {
        pad: &pad,
        moved: mouse.moved(),
        clicked: mouse.clicked(),
        // A long pause, as after loading, is not a held button.
        seconds: time.delta_secs().min(0.25),
        windows: &known.windows,
        targets: &known.targets,
        context: *known.context,
        settings: &known.settings,
    };
    let out = focus.step(&frame, &mut pointer);
    gate.owns_pad = out.owns_pad;
    closing.one = out.close;
    closing.all |= out.close_all;
    presses.write_batch(out.presses);
    scrolls.write_batch(out.scrolls);
}

/// Closes the windows that B or Start asked to close.
fn close_windows(
    windows: Res<MenuWindows>,
    time: Res<Time<Real>>,
    mut closing: ResMut<windows::Closing>,
    mut game: Option<ResMut<crate::Game>>,
    #[cfg(feature = "flash_hud")] mut overlay: Option<ResMut<crate::flash::Overlay>>,
    mut presses: MessageWriter<MenuPress>,
) {
    let Some(id) = closing.step(&windows, time.delta_secs().min(0.25)) else {
        return;
    };
    let Some(window) = windows.get(id.as_str()) else {
        return;
    };
    let done = windows::shut(
        window,
        game.as_deref_mut(),
        #[cfg(feature = "flash_hud")]
        overlay.as_deref_mut(),
    );
    if !done {
        presses.write(MenuPress {
            window: Some(id),
            target: None,
            act: MenuAct::Close,
        });
    }
}
