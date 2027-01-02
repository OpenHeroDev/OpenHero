//! Moves the focus and works the pointer from what the gamepad did. Nothing
//! here touches Bevy's world, so the tests can run it frame by frame.

use std::collections::HashMap;

use bevy::prelude::*;
use input::PadButton;

use super::device::{DeviceSwitch, MenuDevice, MenuPad, Role, StartButton, StartPress};
use super::nav::{self, Dir, Origin, Repeat, Scope, Step, modal_floor};
use super::pointer::MenuPointer;
use super::targets::{LiveTarget, MenuTargets, Name, TargetKey};
use super::windows::{Layer, MenuContext, MenuWindows, OpenWindow, WindowId};
use super::{MenuAct, MenuFocusSettings, MenuPress, MenuScroll, ScrollBy};

/// How long A has to be held before the D-pad picks an item up that A also
/// clicks, in seconds. A shorter overlap of the two buttons is a click and then
/// a move.
const PICK_UP: f32 = 0.15;
/// How many frames a target may be missing before the focus goes elsewhere.
/// A window that redraws may need them.
const PATIENCE: u8 = 2;
/// How many frames a list has to scroll by a row.
const SCROLL_FRAMES: u8 = 4;
/// Notches of the wheel in a second with the right stick fully tilted.
const NOTCHES: f32 = 14.0;
/// How long after a notch the focus stays in view instead of moving out of it
/// with the list, in seconds.
const SCROLL_REST: f32 = 0.3;

/// What the A button holds.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
enum Grip {
    #[default]
    Open,
    /// The button is down on a target.
    Held { from: Vec2, since: f32, drag: bool },
    /// An item comes along. The button may be up again by now.
    Carrying { from: Vec2 },
}

/// Where the focus is or was.
#[derive(Debug, Clone, PartialEq)]
struct Place {
    key: TargetKey,
    list: Option<Name>,
    rect: Rect,
}

impl Place {
    fn of(target: &LiveTarget) -> Self {
        Self {
            key: target.key.clone(),
            list: target.list.clone(),
            rect: target.rect,
        }
    }
}

/// Which target has the focus.
#[derive(Resource, Debug, Default)]
pub(crate) struct MenuFocus {
    switch: DeviceSwitch,
    repeat: Repeat,
    start: StartButton,
    /// A button of the ring of windows that has no role in menus.
    ring: StartButton,
    window: Option<WindowId>,
    page: Option<Name>,
    place: Option<Place>,
    /// A target that a window asked for, and for how many more frames.
    wanted: Option<(TargetKey, u8)>,
    /// The windows that had the focus before, the last one at the end.
    history: Vec<WindowId>,
    /// A window that opened and has not had the focus yet.
    fresh: Option<WindowId>,
    /// The last target of each window and page.
    memory: HashMap<(WindowId, Option<Name>), Place>,
    missing: u8,
    grip: Grip,
    /// A button that went down and up within one frame comes up in the next.
    /// The left one does so where it went down.
    left_due: Option<Vec2>,
    right_due: bool,
    /// Where the pointer has to stay for this frame, because a button is down
    /// there or comes up there, even if the focus is elsewhere by now.
    anchor: Option<Vec2>,
    /// A move that waits for the click before it to end.
    queued: Option<Dir>,
    /// A move that waits for a list to scroll.
    scrolling: Option<(Dir, u8)>,
    turned: f32,
    scrolled: f32,
    /// Combat took the gamepad away from the windows.
    suspended: bool,
    was_in_combat: bool,
    has_pad: bool,
}

/// What one frame has to go by.
pub(super) struct Frame<'a> {
    pub pad: &'a MenuPad,
    /// How far the real mouse moved.
    pub moved: Vec2,
    /// A button or the wheel of the real mouse was used.
    pub clicked: bool,
    pub seconds: f32,
    pub windows: &'a MenuWindows,
    pub targets: &'a MenuTargets,
    pub context: MenuContext,
    pub settings: &'a MenuFocusSettings,
}

/// What one frame leads to, apart from the pointer.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Outcome {
    pub owns_pad: bool,
    pub presses: Vec<MenuPress>,
    pub scrolls: Vec<MenuScroll>,
    pub close: Option<WindowId>,
    pub close_all: bool,
}

/// What B does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BackStep {
    CancelDrag,
    LeaveFreePointer,
    LeaveText,
    TargetCancel,
    /// A list and a question are windows too, and they are above the window
    /// that opened them, so they close before it.
    CloseWindow,
}

/// The order in which B goes back.
pub(super) fn back_step(
    carrying: bool,
    free_pointer: bool,
    typing: bool,
    own_cancel: bool,
) -> BackStep {
    if carrying {
        BackStep::CancelDrag
    } else if free_pointer {
        BackStep::LeaveFreePointer
    } else if typing {
        BackStep::LeaveText
    } else if own_cancel {
        BackStep::TargetCancel
    } else {
        BackStep::CloseWindow
    }
}

impl MenuFocus {
    pub(crate) fn device(&self) -> MenuDevice {
        self.switch.device
    }

    /// Whether the menus have the gamepad now.
    pub(crate) fn has_pad(&self) -> bool {
        self.has_pad
    }

    /// Whether the focus marker and the hints should show.
    pub(crate) fn is_shown(&self) -> bool {
        self.has_pad && self.switch.device == MenuDevice::Pad
    }

    /// Whether combat took the gamepad from an open window. Start gives it
    /// back.
    pub(crate) fn waits_for_start(&self) -> bool {
        self.suspended
    }

    pub(crate) fn window(&self) -> Option<&WindowId> {
        self.window.as_ref()
    }

    pub(crate) fn target(&self) -> Option<&TargetKey> {
        self.place.as_ref().map(|p| &p.key)
    }

    /// The focused target's place in physical pixels.
    pub(crate) fn rect(&self) -> Option<Rect> {
        self.place.as_ref().map(|p| p.rect)
    }

    /// Moves the focus to this target as soon as it is on the screen. The
    /// wish ends after a few frames.
    pub(crate) fn go_to(&mut self, key: TargetKey) {
        self.wanted = Some((key, 10));
    }

    fn is_carrying(&self) -> bool {
        matches!(self.grip, Grip::Carrying { .. })
    }

    /// Lets go of everything, because the menus lose the gamepad or the mouse
    /// takes over. A button that is down comes up where it went down, so the
    /// pointer stays the gamepad's for that one frame more.
    fn let_go(&mut self, pointer: &mut MenuPointer) {
        if pointer.pad && (pointer.left.down || pointer.right.down) {
            pointer.left.release();
            pointer.right.release();
            if let Grip::Held { from, .. } | Grip::Carrying { from } = self.grip {
                pointer.at = Some(from);
            }
            pointer.cancelled = self.is_carrying();
        } else {
            (pointer.pad, pointer.at) = (false, None);
        }
        (pointer.node, pointer.free) = (None, None);
        (pointer.stick, pointer.carrying, pointer.on_movie) = (Vec2::ZERO, false, false);
        self.grip = Grip::Open;
        (self.left_due, self.right_due) = (None, false);
        (self.queued, self.scrolling) = (None, None);
        self.repeat.stop();
    }

    /// Works out one frame.
    pub(super) fn step(&mut self, f: &Frame, pointer: &mut MenuPointer) -> Outcome {
        let mut out = Outcome::default();
        pointer.next_frame();
        let device_before = self.switch.device;
        self.switch.step(f.moved, f.clicked, f.pad.used, f.seconds);
        let was_in_combat = std::mem::replace(&mut self.was_in_combat, f.context.in_combat);
        self.has_pad = false;
        self.anchor = None;

        let Some(top) = f.windows.top().filter(|_| f.settings.enabled) else {
            self.suspended = false;
            (self.window, self.page, self.place) = (None, None, None);
            self.history.clear();
            self.fresh = None;
            self.stop_holds();
            self.let_go(pointer);
            return out;
        };
        let opened = self.newest(f.windows).map(|w| w.id.clone());
        let has_opened = opened.is_some();
        self.fresh = opened.or(self.fresh.take());
        let list = f.windows.list();
        let window_reads = modal_floor(list).is_none() && list.iter().any(|w| w.reads_pad);
        if f.context.other_reader.is_some() || window_reads {
            self.stop_holds();
            self.let_go(pointer);
            return out;
        }

        // Combat takes the gamepad from the windows until Start is pressed or
        // the player opens another window. Questions keep it. A window that
        // opens by itself must not take the gamepad in a fight.
        let by_player = f
            .windows
            .iter()
            .any(|w| !w.is_passive() && !w.opens_itself && f.windows.opened().contains(&w.id));
        if f.context.in_combat && !was_in_combat {
            self.suspended = true;
        } else if by_player {
            self.suspended = false;
        } else if has_opened && f.context.in_combat && self.window.is_none() {
            self.suspended = true;
        }
        let start_ring = f.settings.ring_on(PadButton::Start);
        if self.suspended && !top.keeps_pad {
            self.let_go(pointer);
            self.stop_holds();
            if f.pad.has(Role::Start) {
                // The game must not see this press, so it is the menus' from
                // this frame on.
                self.suspended = false;
                if start_ring == Some(true) {
                    self.start.begin(true);
                }
                (out.owns_pad, self.has_pad) = (true, true);
            }
            return out;
        }
        (out.owns_pad, self.has_pad) = (true, true);
        if self.switch.device == MenuDevice::Mouse {
            self.stop_holds();
            self.let_go(pointer);
            return out;
        }

        pointer.pad = true;
        // A move waits until these are through.
        let lifting = self.left_due.is_some() || self.right_due;
        if let Some(from) = self.left_due.take() {
            pointer.left.release();
            self.anchor = Some(from);
        }
        if std::mem::take(&mut self.right_due) {
            pointer.right.release();
        }
        if let Grip::Held { since, .. } = &mut self.grip {
            *since += f.seconds;
        }
        self.scrolled = (self.scrolled - f.seconds).max(0.0);
        self.settle(f, pointer, &mut out);

        // The first press after the mouse only shows the focus, unless its
        // button does not need a target. A press also does nothing in a frame
        // that still ends the one before.
        let woke = device_before == MenuDevice::Mouse;
        let waking = woke || self.anchor.is_some();
        let mut ring = f.pad.ring.pressed;
        if f.pad.has(Role::Start) {
            match start_ring {
                // Only then does Start have to tell a tap from a hold.
                Some(true) => self.start.begin(false),
                Some(false) => ring = true,
                None => out.close_all = true,
            }
        }
        let start_up = f.pad.released.contains(&Role::Start);
        let hold_time = f.settings.hold_time;
        match self.start.step(start_up, f.seconds, hold_time) {
            Some(StartPress::Tap) => out.close_all = true,
            Some(StartPress::Hold) => ring = true,
            None => {}
        }
        if f.pad.ring.began {
            self.ring.begin(true);
        }
        let held = self.ring.step(f.pad.ring.ended, f.seconds, hold_time);
        ring |= held.is_some();
        if ring {
            out.presses.push(self.press(MenuAct::Ring));
        }

        let held = |dir| f.pad.held.contains(&Role::Move(dir));
        let pressed = f.pad.direction();
        let asked = self.repeat.step(pressed, held, f.seconds, f.settings);
        match self.queued.take().or(asked.filter(|_| !woke)) {
            Some(dir) if lifting => self.queued = Some(dir),
            Some(dir) if self.scrolling.is_none() => self.go(dir, f, pointer, &mut out),
            _ => self.after_scroll(f, &mut out),
        }

        for role in &f.pad.pressed {
            match role {
                Role::Accept if !waking => self.accept(f, pointer),
                Role::Second if self.is_windows_second(f, pointer) => {
                    if self.grip == Grip::Open {
                        out.presses.push(self.press(MenuAct::Second));
                    }
                }
                Role::Second if !waking => self.second(f, pointer),
                Role::Options if !waking && self.grip == Grip::Open => {
                    if let Some(t) = self.live(f).filter(|t| t.actions.options.is_some()) {
                        let own = t.marks.own_options;
                        out.presses.push(self.press(MenuAct::Options { own }));
                    }
                }
                Role::Back => self.back(f, pointer, &mut out),
                Role::Tab(by) => out.presses.push(self.press(MenuAct::Tab(*by))),
                Role::Page(by) => out.presses.push(self.press(MenuAct::Page(*by))),
                Role::FreePointer => out.presses.push(self.press(MenuAct::FreePointer)),
                _ => {}
            }
        }
        if f.pad.released.contains(&Role::Accept)
            && let Grip::Held { from, .. } = self.grip
        {
            self.grip = Grip::Open;
            self.lift_left(from, pointer);
            if self.live(f).is_some_and(|t| t.actions.text) && pointer.free.is_none() {
                out.presses.push(self.press(MenuAct::EditText));
            }
        }
        let let_go = |role| f.pad.released.contains(&role);
        if pointer.right.down
            && (let_go(Role::Second) || (self.grip == Grip::Open && let_go(Role::Accept)))
        {
            self.lift_right(pointer);
        }
        self.turn_stick(f, pointer);

        // The pointer goes where the focus is now, so a move and a press in
        // the same frame meet.
        let live = self.live(f);
        if let Grip::Held { from, .. } = self.grip
            && pointer.free.is_none()
        {
            self.anchor = Some(from);
        }
        let node = |t: &LiveTarget| t.entity.filter(|_| t.interacts);
        (pointer.at, pointer.node) = if let Some(at) = self.anchor {
            // A target that left takes its node along, and what lies there
            // now is looked up instead.
            let same = live.filter(|t| t.point().distance(at) < 0.5);
            (Some(at), same.and_then(node))
        } else if let Some(free) = pointer.free {
            (Some(free), None)
        } else if let Some(t) = live {
            (Some(t.point()), node(t))
        } else {
            (self.place.as_ref().map(|p| p.rect.center()), None)
        };
        pointer.on_movie = pointer.free.is_none() && live.is_some_and(|t| t.entity.is_none());
        pointer.carrying = self.is_carrying();
        out
    }

    fn stop_holds(&mut self) {
        self.start.stop();
        self.ring.stop();
    }

    fn press(&self, act: MenuAct) -> MenuPress {
        MenuPress {
            window: self.window.clone(),
            target: self.place.as_ref().map(|p| p.key.id.clone()),
            act,
        }
    }

    fn live<'a>(&self, f: &Frame<'a>) -> Option<&'a LiveTarget> {
        f.targets.find(&self.place.as_ref()?.key)
    }

    /// Lets go of the left button, which went down at `from`. The free
    /// pointer lets go where it is.
    fn lift_left(&mut self, from: Vec2, pointer: &mut MenuPointer) {
        let from = pointer.free.unwrap_or(from);
        self.anchor = Some(from);
        if pointer.left.pressed {
            self.left_due = Some(from);
        } else {
            pointer.left.release();
        }
    }

    fn lift_right(&mut self, pointer: &mut MenuPointer) {
        if pointer.right.pressed {
            self.right_due = true;
        } else {
            pointer.right.release();
        }
    }

    /// The highest window that opened this frame.
    fn newest<'a>(&self, windows: &'a MenuWindows) -> Option<&'a OpenWindow> {
        windows
            .iter()
            .rev()
            .find(|w| !w.is_passive() && windows.opened().contains(&w.id))
    }

    /// Which window should have the focus.
    fn choose_window(&self, windows: &MenuWindows) -> Option<WindowId> {
        if let Some(modal) = modal_floor(windows.list()) {
            return Some(windows.list()[modal].id.clone());
        }
        let carrying = self.is_carrying();
        let open = |id: &&WindowId| {
            windows
                .get(id.as_str())
                .is_some_and(|w| carrying || !w.is_passive())
        };
        self.fresh
            .as_ref()
            .filter(|_| !carrying)
            .filter(open)
            .or_else(|| self.window.as_ref().filter(open))
            .or_else(|| self.history.iter().rev().find(open))
            .or_else(|| windows.top().map(|w| &w.id))
            .cloned()
    }

    /// Keeps the focus on something that exists.
    fn settle(&mut self, f: &Frame, pointer: &mut MenuPointer, out: &mut Outcome) {
        let Some(window) = self.choose_window(f.windows) else {
            return;
        };
        if self.fresh.as_ref() == Some(&window) {
            self.fresh = None;
        }
        let traits = f.targets.traits(&window);
        let page = traits.and_then(|t| t.page.clone());
        let new_window = self.window.as_ref() != Some(&window);
        let new_page = new_window || self.page != page;
        if new_window {
            // The window with the item is gone, or a question came up.
            self.cancel(pointer);
            pointer.free = None;
            if let Some(old) = self.window.replace(window.clone()) {
                self.history.retain(|w| *w != old && *w != window);
                self.history.push(old);
            }
            self.history.retain(|w| f.windows.is_open(w.as_str()));
        }
        self.page = page;
        if new_page {
            self.scrolling = None;
        }

        let carrying = self.is_carrying();
        let inside: Vec<&LiveTarget> = f
            .targets
            .live()
            .iter()
            .filter(|t| {
                t.key.window == window && !t.marks.ignored && (carrying || !t.marks.drop_only)
            })
            .collect();
        if let Some((key, frames)) = self.wanted.take() {
            if let Some(t) = inside.iter().find(|t| t.key == key) {
                self.focus(t, f, out);
                return;
            }
            self.wanted = (frames > 0).then(|| (key, frames - 1));
        }

        let place = self.place.clone().filter(|_| !new_window);
        let here = place
            .as_ref()
            .and_then(|p| inside.iter().find(|t| t.key == p.key));
        if let Some(here) = here {
            self.missing = 0;
            if self.scrolled > 0.0 && !here.is_shown() {
                // The list was scrolled from under the focus.
                let shown = inside.iter().filter(|t| t.is_shown()).copied();
                if let Some(t) = nearest(place.as_ref(), shown, true) {
                    self.focus(t, f, out);
                    return;
                }
            }
            self.place = Some(Place::of(here));
            self.remember(f.windows);
            return;
        }
        // A press cannot wait for the target to come back.
        if place.is_some() && !new_page && self.missing < PATIENCE && f.pad.pressed.is_empty() {
            self.missing += 1;
            return;
        }
        // The first focus is not on a part that another window hides, unless
        // there is nothing else.
        let list = f.windows.list();
        let any_seen = inside.iter().any(|t| !nav::is_buried(t, list));
        let all = || {
            let seen = |t: &&LiveTarget| !any_seen || !nav::is_buried(t, list);
            inside
                .iter()
                .copied()
                .filter(|t| !t.marks.aside)
                .filter(seen)
        };
        let last = self
            .memory
            .get(&(window.clone(), self.page.clone()))
            .cloned();
        let pick = if new_page || place.is_none() {
            all()
                .find(|t| last.as_ref().is_some_and(|l| l.key == t.key))
                .or_else(|| all().find(|t| t.marks.first))
                .or_else(|| nearest(last.as_ref(), all(), true))
                .or_else(|| all().next())
        } else {
            // What moved up into the place of something sold comes next.
            nearest(place.as_ref(), all(), true).or_else(|| nearest(place.as_ref(), all(), false))
        };
        match pick {
            Some(t) => self.focus(t, f, out),
            None if new_page => self.place = None,
            None => {}
        }
    }

    fn focus(&mut self, target: &LiveTarget, f: &Frame, out: &mut Outcome) {
        self.missing = 0;
        self.place = Some(Place::of(target));
        if self.window.as_ref() != Some(&target.key.window) {
            if let Some(old) = self.window.replace(target.key.window.clone()) {
                self.history.retain(|w| *w != old);
                self.history.push(old);
            }
            let traits = f.targets.traits(&target.key.window);
            self.page = traits.and_then(|t| t.page.clone());
        }
        self.remember(f.windows);
        if let Some(by) = target.out_of_view() {
            out.scrolls.push(MenuScroll {
                window: target.key.window.clone(),
                by: ScrollBy::IntoView {
                    target: target.key.id.clone(),
                    by,
                },
            });
        }
    }

    /// Notes the target for the next time its window or tab has the focus.
    /// Questions and lists always start afresh.
    fn remember(&mut self, windows: &MenuWindows) {
        let Some(place) = &self.place else { return };
        let window = &place.key.window;
        let lasts = windows
            .get(window.as_str())
            .is_some_and(|w| w.layer < Layer::Question);
        if lasts {
            let key = (window.clone(), self.page.clone());
            self.memory.insert(key, place.clone());
        }
    }

    /// One move of the D-pad.
    fn go(&mut self, dir: Dir, f: &Frame, pointer: &mut MenuPointer, out: &mut Outcome) {
        match self.grip {
            Grip::Held { from, since, drag } if drag && since >= PICK_UP => {
                self.grip = Grip::Carrying { from };
            }
            Grip::Held { from, .. } => {
                // The click ends on its own target, and the move follows.
                self.grip = Grip::Open;
                self.lift_left(from, pointer);
                self.queued = Some(dir);
                return;
            }
            Grip::Open | Grip::Carrying { .. } => {}
        }
        if pointer.right.down {
            self.lift_right(pointer);
            self.queued = Some(dir);
            return;
        }
        if let Some(at) = pointer.free.take() {
            // The focus takes over from the free pointer where that stands.
            let from = Place {
                key: TargetKey {
                    window: WindowId::from(""),
                    id: "".into(),
                },
                list: None,
                rect: Rect::from_center_size(at, Vec2::ZERO),
            };
            let window = self.window.clone();
            let inside = f.targets.live().iter().filter(|t| {
                Some(&t.key.window) == window.as_ref() && !t.marks.ignored && !t.marks.drop_only
            });
            if let Some(t) = nearest(Some(&from), inside, false) {
                self.focus(t, f, out);
            }
            return;
        }
        let Some(target) = self.live(f) else {
            // The window has nothing but a part at its edge.
            let mut all = f.targets.live().iter();
            let first = all.find(|t| Some(&t.key.window) == self.window.as_ref() && t.marks.aside);
            if let Some(t) = first.filter(|_| self.place.is_none()) {
                self.focus(t, f, out);
            }
            return;
        };
        if !self.is_carrying() && target.actions.adjust.is_some_and(|a| a.has(dir)) {
            out.presses.push(self.press(MenuAct::Adjust(dir)));
            return;
        }
        match self.search(dir, target, f) {
            Step::To(i) => self.focus(&f.targets.live()[i], f, out),
            Step::ScrollList => {
                self.scrolling = Some((dir, SCROLL_FRAMES));
                if let Some(list) = target.list.clone() {
                    out.scrolls.push(MenuScroll {
                        window: target.key.window.clone(),
                        by: ScrollBy::Row { list, dir },
                    });
                }
            }
            Step::Stay => {}
        }
    }

    fn search(&self, dir: Dir, target: &LiveTarget, f: &Frame) -> Step {
        let from = Origin {
            key: &target.key,
            list: target.list.as_ref(),
            rect: target.rect,
            neighbour: target.marks.neighbour(dir).clone(),
        };
        let scope = Scope {
            targets: f.targets.live(),
            windows: f.windows.list(),
            carrying: self.is_carrying(),
            list_goes_on: f.targets.list_goes_on(target, dir),
        };
        nav::next(&from, dir, &scope)
    }

    /// Ends a move that waited for its list to scroll.
    fn after_scroll(&mut self, f: &Frame, out: &mut Outcome) {
        let Some((dir, frames)) = self.scrolling else {
            return;
        };
        self.scrolling = (frames > 1).then(|| (dir, frames - 1));
        let Some(target) = self.live(f) else { return };
        if let Step::To(i) = self.search(dir, target, f) {
            let next = &f.targets.live()[i];
            if next.key.window == target.key.window && next.list == target.list {
                self.scrolling = None;
                self.focus(next, f, out);
            }
        }
    }

    fn accept(&mut self, f: &Frame, pointer: &mut MenuPointer) {
        let target = self.live(f);
        // A target that is still scrolling into view is not where the pointer
        // stands. Only a node with an `Interaction` can be pressed then.
        let reachable = |t: &LiveTarget| t.is_shown() || t.interacts;
        match self.grip {
            Grip::Carrying { .. } => {
                if target.is_some_and(reachable) {
                    pointer.left.release();
                    self.grip = Grip::Open;
                }
            }
            Grip::Held { .. } => {}
            Grip::Open if self.left_due.is_some() || pointer.left.down => {}
            Grip::Open => {
                let (from, drag) = if let Some(free) = pointer.free {
                    (free, false)
                } else if let Some(t) = target
                    .filter(|t| t.actions.click.is_some() || t.actions.drag)
                    .filter(|t| reachable(t))
                {
                    (t.point(), t.actions.drag)
                } else {
                    // Some parts, such as the items of the loot window, only
                    // take a right click. A does the same as X there.
                    if target.is_some_and(|t| t.actions.click.is_none()) {
                        self.second(f, pointer);
                    }
                    return;
                };
                pointer.left.press();
                let lifts = target.is_some_and(|t| t.actions.lifts());
                self.grip = if lifts && pointer.free.is_none() {
                    Grip::Carrying { from }
                } else {
                    Grip::Held {
                        from,
                        since: 0.0,
                        drag,
                    }
                };
            }
        }
    }

    /// Whether X is for the whole window. The free pointer still right-clicks
    /// with it.
    fn is_windows_second(&self, f: &Frame, pointer: &MenuPointer) -> bool {
        let traits = self.window.as_ref().and_then(|w| f.targets.traits(w));
        pointer.free.is_none() && traits.is_some_and(|t| t.second.is_some())
    }

    fn second(&mut self, f: &Frame, pointer: &mut MenuPointer) {
        let allowed = pointer.free.is_some()
            || self
                .live(f)
                .is_some_and(|t| t.actions.second.is_some() && (t.is_shown() || t.interacts));
        if allowed && self.grip == Grip::Open && !pointer.right.down {
            pointer.right.press();
        }
    }

    /// Puts a carried item back where it came from. A click that has not
    /// ended yet ends on its own target.
    fn cancel(&mut self, pointer: &mut MenuPointer) {
        let from = match std::mem::take(&mut self.grip) {
            Grip::Open => return,
            Grip::Held { from, .. } => from,
            Grip::Carrying { from } => {
                pointer.cancelled = true;
                from
            }
        };
        pointer.left.release();
        self.anchor = Some(from);
    }

    fn back(&mut self, f: &Frame, pointer: &mut MenuPointer, out: &mut Outcome) {
        if matches!(self.grip, Grip::Held { .. }) {
            return;
        }
        let Some(window) = self.window.as_ref() else {
            return;
        };
        let layer = f.windows.get(window.as_str()).map(|w| w.layer);
        // The keyboard and a question above the text field close first.
        let typing = f.context.typing && layer.is_some_and(|l| l < Layer::Question);
        let own = self.live(f).is_some_and(|t| t.marks.own_cancel);
        match back_step(self.is_carrying(), pointer.free.is_some(), typing, own) {
            BackStep::CancelDrag => self.cancel(pointer),
            BackStep::LeaveFreePointer => pointer.free = None,
            BackStep::LeaveText => out.presses.push(self.press(MenuAct::LeaveText)),
            BackStep::TargetCancel => out.presses.push(self.press(MenuAct::TargetCancel)),
            BackStep::CloseWindow => out.close = Some(window.clone()),
        }
    }

    fn turn_stick(&mut self, f: &Frame, pointer: &mut MenuPointer) {
        pointer.stick = f.pad.stick;
        let own = self
            .window
            .as_ref()
            .and_then(|w| f.targets.traits(w))
            .is_some_and(|t| t.own_stick);
        let tilt = f.pad.stick.y;
        if own || pointer.free.is_some() || tilt == 0.0 || f.pad.stick.x.abs() > tilt.abs() {
            self.turned = 0.0;
            return;
        }
        // The first notch comes at once.
        if self.turned == 0.0 || self.turned.signum() != tilt.signum() {
            self.turned = tilt.signum();
        } else {
            self.turned += tilt * NOTCHES * f.seconds;
        }
        if self.turned.abs() >= 1.0 {
            pointer.wheel = self.turned.signum();
            // Not to nothing, which would start over with a notch at once.
            self.turned = tilt.signum() * f32::EPSILON;
            self.scrolled = SCROLL_REST;
        }
    }
}

/// The target closest to a place, in its list only or anywhere.
fn nearest<'a>(
    place: Option<&Place>,
    targets: impl Iterator<Item = &'a LiveTarget>,
    same_list: bool,
) -> Option<&'a LiveTarget> {
    let place = place?;
    let at = place.rect.center();
    targets
        .filter(|t| !same_list || (place.list.is_some() && t.list == place.list))
        .min_by(|a, b| {
            let far = |t: &LiveTarget| t.rect.center().distance_squared(at);
            far(a).total_cmp(&far(b))
        })
}
