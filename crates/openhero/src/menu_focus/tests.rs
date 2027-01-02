//! Runs the focus frame by frame on layouts like those of the real windows,
//! and the button states in a small Bevy app.

use bevy::input::gamepad::GamepadButton;
use bevy::prelude::*;

use super::Axis;
use super::device::{DeviceSwitch, MenuPad, Role, StartButton, StartPress};
use super::drive::{BackStep, Frame, Outcome, back_step};
use super::nav::Repeat;
use super::pointer::{KeptInteractions, keep_interactions, set_interactions};
use super::windows::Closing;
use super::*;

const FRAME: f32 = 1.0 / 60.0;

/// The menus without a game around them.
#[derive(Default)]
struct Sim {
    windows: MenuWindows,
    targets: MenuTargets,
    focus: MenuFocus,
    pointer: MenuPointer,
    settings: MenuFocusSettings,
    context: MenuContext,
    held: Vec<Role>,
}

impl Sim {
    /// A gamepad was used last, and these windows are open.
    fn with(windows: &[&str]) -> Self {
        let mut sim = Self::default();
        for id in windows {
            sim.windows.open(OpenWindow::new(*id));
        }
        sim
    }

    fn show(&mut self, window: &str, parts: Vec<Reported>) {
        self.targets.report(window, parts);
    }

    fn run(&mut self, pad: MenuPad, moved: Vec2) -> Outcome {
        self.windows.update(Vec::new());
        self.targets.forget(self.windows.closed());
        self.targets
            .gather(&self.windows, std::iter::empty(), std::iter::empty());
        let frame = Frame {
            pad: &pad,
            moved,
            clicked: false,
            seconds: FRAME,
            windows: &self.windows,
            targets: &self.targets,
            context: self.context,
            settings: &self.settings,
        };
        self.focus.step(&frame, &mut self.pointer)
    }

    /// One frame in which these buttons go down and up.
    fn frame(&mut self, down: &[Role], up: &[Role]) -> Outcome {
        self.held.retain(|r| !up.contains(r));
        self.held.extend_from_slice(down);
        let pad = MenuPad {
            pressed: down.to_vec(),
            released: up.to_vec(),
            held: self.held.clone(),
            used: !down.is_empty(),
            ..default()
        };
        self.run(pad, Vec2::ZERO)
    }

    /// One frame with a real gamepad, of which one button goes down or up.
    fn real(&mut self, pad: &mut Gamepad, button: GamepadButton, down: bool) -> Outcome {
        let buttons = pad.digital_mut();
        buttons.clear();
        if down {
            buttons.press(button);
        } else {
            buttons.release(button);
        }
        let read = MenuPad::read([&*pad], &self.settings);
        pad.digital_mut().clear();
        self.run(read, Vec2::ZERO)
    }

    /// Holds a button of a real gamepad for some time, and lets it go. Gives
    /// what all those frames led to.
    fn hold(&mut self, button: GamepadButton, seconds: f32) -> (Vec<MenuAct>, bool) {
        let mut pad = Gamepad::default();
        let mut all = vec![self.real(&mut pad, button, true)];
        for _ in 1..(seconds / FRAME).ceil() as usize {
            let read = MenuPad::read([&pad], &self.settings);
            all.push(self.run(read, Vec2::ZERO));
        }
        all.push(self.real(&mut pad, button, false));
        all.push(self.idle());
        let acts = all.iter().flat_map(|o| &o.presses).map(|p| p.act);
        (acts.collect(), all.iter().any(|o| o.close_all))
    }

    fn idle(&mut self) -> Outcome {
        self.frame(&[], &[])
    }

    fn wait(&mut self, seconds: f32) {
        for _ in 0..(seconds / FRAME).ceil() as usize {
            self.idle();
        }
    }

    /// Presses a button and lets it go in the next frame.
    fn tap(&mut self, role: Role) -> Outcome {
        let out = self.frame(&[role], &[]);
        self.frame(&[], &[role]);
        out
    }

    /// Uses the gamepad once, so that the focus shows.
    fn wake(&mut self) {
        self.tap(Role::Accept);
        assert!(self.focus.is_shown());
    }

    fn go(&mut self, dir: Dir) -> String {
        self.tap(Role::Move(dir));
        self.at()
    }

    fn at(&self) -> String {
        self.focus
            .target()
            .map_or_else(String::new, |t| t.id.as_str().to_string())
    }
}

fn part(target: MenuTarget, x: f32, y: f32, w: f32, h: f32) -> Reported {
    Reported {
        target,
        rect: Rect::new(x, y, x + w, y + h),
        clip: None,
    }
}

fn button(window: &str, id: &str, x: f32, y: f32) -> Reported {
    part(MenuTarget::new(window, id), x, y, 100.0, 30.0)
}

/// A bag of slots, five in a row, with a button below its right half.
fn bag(slots: usize) -> Vec<Reported> {
    let mut parts: Vec<Reported> = (0..slots)
        .map(|i| {
            let target = MenuTarget::new("bag", TargetId::of("slot", i))
                .in_list("slots")
                .second("Use")
                .drag();
            let (x, y) = ((i % 5) as f32 * 50.0, (i / 5) as f32 * 50.0);
            part(target, x, y, 46.0, 46.0)
        })
        .collect();
    parts.push(button("bag", "sort", 160.0, 300.0));
    parts
}

fn open_bag(slots: usize) -> Sim {
    let mut sim = Sim::with(&["bag"]);
    sim.show("bag", bag(slots));
    sim.wake();
    sim
}

#[test]
fn the_bag_moves_by_slots_and_does_not_wrap() {
    let mut sim = open_bag(20);
    assert_eq!(sim.at(), "slot/0");
    assert_eq!(sim.go(Dir::Left), "slot/0");
    assert_eq!(sim.go(Dir::Up), "slot/0");
    assert_eq!(sim.go(Dir::Right), "slot/1");
    assert_eq!(sim.go(Dir::Down), "slot/6");
    for _ in 0..6 {
        sim.go(Dir::Right);
    }
    assert_eq!(sim.at(), "slot/9");
    sim.go(Dir::Down);
    sim.go(Dir::Down);
    assert_eq!(sim.at(), "slot/19");
    assert_eq!(sim.go(Dir::Down), "sort");
    assert_eq!(sim.go(Dir::Up), "slot/19");
}

#[test]
fn a_short_last_row_can_be_reached() {
    let mut sim = open_bag(7);
    for _ in 0..4 {
        sim.go(Dir::Right);
    }
    assert_eq!(sim.at(), "slot/4");
    assert_eq!(sim.go(Dir::Down), "slot/6");
}

#[test]
fn the_dpad_reaches_every_slot_and_button() {
    let mut sim = open_bag(23);
    let all = sim.targets.live().len();
    let mut seen = std::collections::HashSet::new();
    let mut open = vec![sim.at()];
    while let Some(id) = open.pop() {
        if !seen.insert(id.clone()) {
            continue;
        }
        for dir in Dir::ALL {
            sim.focus.go_to(TargetKey {
                window: "bag".into(),
                id: id.as_str().into(),
            });
            sim.idle();
            open.push(sim.go(dir));
        }
    }
    assert_eq!(seen.len(), all);
}

#[test]
fn a_window_can_name_the_neighbours_of_an_ability() {
    // Three rows of a tree. The middle row has one wide choice off to the
    // side, which the search alone would leave out on the way down.
    let mut sim = Sim::with(&["tree"]);
    let ability = |id: &str| MenuTarget::new("tree", id);
    let down = ability("top").neighbour(Dir::Down, Neighbour::To("side".into()));
    let side = ability("side")
        .neighbour(Dir::Left, Neighbour::Stop)
        .neighbour(Dir::Down, Neighbour::To("gone".into()));
    sim.show(
        "tree",
        vec![
            part(down.first(), 100.0, 0.0, 40.0, 40.0),
            part(side, 300.0, 100.0, 40.0, 40.0),
            part(ability("bottom"), 100.0, 200.0, 40.0, 40.0),
        ],
    );
    sim.wake();
    assert_eq!(sim.at(), "top");
    assert_eq!(sim.go(Dir::Down), "side");
    assert_eq!(sim.go(Dir::Left), "side");
    // The named target is not there, so the search takes over.
    assert_eq!(sim.go(Dir::Down), "bottom");
}

fn offers(first: usize) -> Vec<Reported> {
    (first..first + 4)
        .map(|i| {
            let target = MenuTarget::new("vendor", TargetId::of("offer", i)).in_list("offers");
            part(target, 0.0, (i - first) as f32 * 40.0, 300.0, 38.0)
        })
        .chain([button("vendor", "junk", 0.0, 200.0)])
        .collect()
}

fn offer_list(before: bool, after: bool) -> Vec<MenuList> {
    vec![MenuList {
        window: "vendor".into(),
        list: "offers".into(),
        axis: Axis::Down,
        before,
        after,
    }]
}

#[test]
fn a_vendor_list_scrolls_before_the_focus_leaves_it() {
    let mut sim = Sim::with(&["vendor"]);
    sim.show("vendor", offers(0));
    sim.targets.report_lists("vendor", offer_list(false, true));
    sim.wake();
    for _ in 0..3 {
        sim.go(Dir::Down);
    }
    assert_eq!(sim.at(), "offer/3");
    let out = sim.frame(&[Role::Move(Dir::Down)], &[]);
    assert_eq!(sim.at(), "offer/3");
    assert_eq!(
        out.scrolls,
        [MenuScroll {
            window: "vendor".into(),
            by: ScrollBy::Row {
                list: "offers".into(),
                dir: Dir::Down
            }
        }]
    );
    // The window scrolls by one row, and that was the last one.
    sim.show("vendor", offers(1));
    sim.targets.report_lists("vendor", offer_list(true, false));
    sim.frame(&[], &[Role::Move(Dir::Down)]);
    assert_eq!(sim.at(), "offer/4");
    assert_eq!(sim.go(Dir::Down), "junk");
}

#[test]
fn preferences_go_from_the_sidebar_to_the_rows_and_change_sliders() {
    let mut sim = Sim::with(&["prefs"]);
    let mut parts: Vec<Reported> = (0..4)
        .map(|i| {
            let target = MenuTarget::new("prefs", TargetId::of("page", i)).in_list("sidebar");
            part(target, 0.0, i as f32 * 40.0, 150.0, 36.0)
        })
        .collect();
    parts.push(part(
        MenuTarget::new("prefs", "shadows").in_list("rows"),
        200.0,
        0.0,
        400.0,
        36.0,
    ));
    parts.push(part(
        MenuTarget::new("prefs", "volume")
            .in_list("rows")
            .adjust(Axis::Across),
        200.0,
        40.0,
        400.0,
        36.0,
    ));
    sim.show("prefs", parts);
    sim.wake();
    assert_eq!(sim.go(Dir::Down), "page/1");
    assert_eq!(sim.go(Dir::Right), "volume");
    let out = sim.tap(Role::Move(Dir::Left));
    assert_eq!(sim.at(), "volume");
    assert_eq!(out.presses[0].act, MenuAct::Adjust(Dir::Left));
    // A does not set the slider to where the pointer stands.
    sim.frame(&[Role::Accept], &[]);
    assert!(!sim.pointer.left.pressed);
    sim.frame(&[], &[Role::Accept]);
    assert_eq!(sim.go(Dir::Up), "shadows");
    assert_eq!(sim.go(Dir::Left), "page/0");
}

#[test]
fn a_held_direction_repeats_after_the_delay() {
    let settings = MenuFocusSettings {
        repeat_delay: 0.3,
        repeat_speed: 10.0,
        ..default()
    };
    let mut repeat = Repeat::default();
    let mut step = |pressed, held: bool| repeat.step(pressed, |_| held, 0.05, &settings);
    assert_eq!(step(Some(Dir::Down), true), Some(Dir::Down));
    let moves: Vec<bool> = (0..12).map(|_| step(None, true).is_some()).collect();
    assert!(!moves[..5].contains(&true));
    let count = moves.iter().filter(|m| **m).count();
    assert!((3..=4).contains(&count), "{moves:?}");
    assert_eq!(step(None, false), None);
    // A direction that was down before the menus had the gamepad stays quiet.
    assert_eq!(step(None, true), None);
}

#[test]
fn focus_stays_on_the_slot_after_a_sale() {
    let mut sim = open_bag(20);
    sim.go(Dir::Right);
    sim.show("bag", Vec::new());
    sim.idle();
    sim.show("bag", bag(20));
    sim.idle();
    assert_eq!(sim.at(), "slot/1");
}

#[test]
fn focus_goes_to_the_row_that_takes_a_sold_ones_place() {
    let mut sim = Sim::with(&["vendor"]);
    let rows = |ids: &[&str]| {
        ids.iter()
            .enumerate()
            .map(|(i, id)| {
                let target = MenuTarget::new("vendor", *id).in_list("rows");
                part(target, 0.0, i as f32 * 40.0, 300.0, 38.0)
            })
            .collect::<Vec<_>>()
    };
    sim.show("vendor", rows(&["a", "b", "c"]));
    sim.wake();
    assert_eq!(sim.go(Dir::Down), "b");
    sim.show("vendor", rows(&["a", "c"]));
    sim.wait(0.1);
    assert_eq!(sim.at(), "c");
    sim.show("vendor", rows(&["a"]));
    sim.wait(0.1);
    assert_eq!(sim.at(), "a");
}

#[test]
fn each_tab_remembers_its_target() {
    let mut sim = Sim::with(&["sheet"]);
    let tab = |sim: &mut Sim, page: &str| {
        let traits = WindowTraits {
            page: Some(page.into()),
            ..default()
        };
        sim.targets.set_traits("sheet", traits);
        let parts = (0..3)
            .map(|i| button("sheet", &format!("{page}/{i}"), 0.0, i as f32 * 40.0))
            .collect();
        sim.show("sheet", parts);
        sim.idle();
    };
    tab(&mut sim, "gear");
    sim.wake();
    assert_eq!(sim.go(Dir::Down), "gear/1");
    assert_eq!(sim.tap(Role::Tab(1)).presses[0].act, MenuAct::Tab(1));
    tab(&mut sim, "stats");
    assert_eq!(sim.at(), "stats/0");
    tab(&mut sim, "gear");
    assert_eq!(sim.at(), "gear/1");
}

#[test]
fn a_closed_window_gives_the_focus_back() {
    let mut sim = open_bag(20);
    sim.go(Dir::Right);
    sim.windows.open(OpenWindow::question("ask"));
    sim.show(
        "ask",
        vec![
            button("ask", "yes", 0.0, 400.0),
            part(
                MenuTarget::new("ask", "no").first(),
                200.0,
                400.0,
                90.0,
                30.0,
            ),
        ],
    );
    sim.idle();
    assert_eq!(sim.at(), "no");
    assert_eq!(sim.go(Dir::Left), "yes");
    // The question is modal, so the bag is out of reach.
    assert_eq!(sim.go(Dir::Up), "yes");
    sim.windows.close("ask");
    sim.idle();
    assert_eq!(sim.at(), "slot/1");
    assert_eq!(sim.focus.window().unwrap().as_str(), "bag");
}

#[test]
fn focus_goes_to_another_window_but_not_to_its_hidden_part() {
    let mut sim = Sim::with(&["left"]);
    sim.show("left", vec![button("left", "a", 0.0, 0.0)]);
    sim.wake();
    sim.windows.open(OpenWindow::new("right"));
    sim.show("right", vec![button("right", "b", 500.0, 0.0)]);
    sim.idle();
    assert_eq!(sim.at(), "b");
    assert_eq!(sim.go(Dir::Left), "a");
    assert_eq!(sim.go(Dir::Right), "b");
    let over = Rect::new(0.0, 0.0, 300.0, 300.0);
    sim.windows.open(OpenWindow::new("right").rect(Some(over)));
    assert_eq!(sim.go(Dir::Left), "b");
}

#[test]
fn b_goes_back_one_step_at_a_time() {
    assert_eq!(back_step(true, true, true, true), BackStep::CancelDrag);
    assert_eq!(
        back_step(false, true, true, true),
        BackStep::LeaveFreePointer
    );
    assert_eq!(back_step(false, false, true, true), BackStep::LeaveText);
    assert_eq!(back_step(false, false, false, true), BackStep::TargetCancel);
    assert_eq!(back_step(false, false, false, false), BackStep::CloseWindow);

    let mut sim = open_bag(5);
    sim.windows
        .open(OpenWindow::new("sort_list").layer(Layer::List));
    sim.show("sort_list", vec![button("sort_list", "name", 0.0, 0.0)]);
    sim.idle();
    let out = sim.tap(Role::Back);
    assert_eq!(out.close.unwrap().as_str(), "sort_list");
    sim.windows.close("sort_list");
    sim.idle();
    let out = sim.tap(Role::Back);
    assert_eq!(out.close.unwrap().as_str(), "bag");
}

#[test]
fn a_click_goes_down_and_up_on_the_same_place() {
    let mut sim = open_bag(5);
    sim.frame(&[Role::Accept], &[]);
    assert!(sim.pointer.left.pressed && sim.pointer.left.down);
    let at = sim.pointer.at;
    assert_eq!(at, Some(Vec2::splat(23.0)));
    // The window redraws without that slot while the button is down.
    sim.show("bag", vec![button("bag", "sort", 160.0, 300.0)]);
    sim.wait(0.1);
    assert_eq!(sim.pointer.at, at);
    sim.frame(&[], &[Role::Accept]);
    assert!(sim.pointer.left.released && !sim.pointer.left.down);
    assert_eq!(sim.pointer.at, at);
}

#[test]
fn a_uses_the_right_click_where_the_left_one_does_nothing() {
    let mut sim = Sim::with(&["loot"]);
    let item = MenuTarget::new("loot", "item").no_click().second("Take");
    sim.show("loot", vec![part(item, 0.0, 0.0, 200.0, 60.0)]);
    sim.wake();
    sim.wait(0.1);
    sim.frame(&[Role::Accept], &[]);
    assert!(sim.pointer.right.pressed && !sim.pointer.left.down);
    sim.frame(&[], &[Role::Accept]);
    assert!(sim.pointer.right.released && !sim.pointer.left.released);
}

#[test]
fn x_does_what_the_window_wants_where_it_has_a_use_for_it() {
    let mut sim = Sim::with(&["loot"]);
    let take = WindowTraits {
        second: Some("Take all".into()),
        ..default()
    };
    sim.targets.set_traits("loot", take);
    // The first press after the mouse counts, because it needs no target.
    let out = sim.tap(Role::Second);
    assert_eq!(out.presses.len(), 1);
    assert!(out.presses[0].is_for("loot") && out.presses[0].act == MenuAct::Second);
    assert_eq!(sim.pointer.right, Edge::default());

    let item = MenuTarget::new("loot", "item").no_click().second("Take");
    sim.show("loot", vec![part(item, 0.0, 0.0, 200.0, 60.0)]);
    sim.idle();
    let out = sim.frame(&[Role::Second], &[]);
    assert_eq!(out.presses[0].act, MenuAct::Second);
    assert_eq!(sim.pointer.right, Edge::default());
    sim.frame(&[], &[Role::Second]);
    // A still takes the one item that has the focus.
    let out = sim.frame(&[Role::Accept], &[]);
    assert!(out.presses.is_empty() && sim.pointer.right.pressed);
    sim.frame(&[], &[Role::Accept]);
    // The free pointer keeps its right click.
    sim.pointer.set_free(Some(Vec2::splat(20.0)));
    let out = sim.frame(&[Role::Second], &[]);
    assert!(out.presses.is_empty() && sim.pointer.right.pressed);
}

#[test]
fn a_tap_within_one_frame_still_goes_down_and_up() {
    let mut sim = open_bag(5);
    sim.frame(&[Role::Accept], &[Role::Accept]);
    sim.held.clear();
    assert!(sim.pointer.left.pressed && !sim.pointer.left.released);
    sim.idle();
    assert!(sim.pointer.left.released && !sim.pointer.left.pressed);
    sim.idle();
    assert_eq!(sim.pointer.left, Edge::default());
}

#[test]
fn the_dpad_picks_an_item_up_and_a_puts_it_down() {
    let mut sim = open_bag(20);
    sim.frame(&[Role::Accept], &[]);
    sim.wait(0.2);
    assert_eq!(sim.go(Dir::Right), "slot/1");
    assert!(sim.pointer.is_carrying() && sim.pointer.left.down);
    sim.frame(&[], &[Role::Accept]);
    assert!(sim.pointer.left.down, "letting go of A does not drop it");
    sim.go(Dir::Down);
    sim.frame(&[Role::Accept], &[]);
    assert!(sim.pointer.left.released && !sim.pointer.is_carrying());
    assert_eq!(sim.pointer.at, Some(Vec2::new(73.0, 73.0)));
    sim.frame(&[], &[Role::Accept]);
    assert_eq!(sim.pointer.left, Edge::default());
}

#[test]
fn b_puts_a_carried_item_back() {
    let mut sim = open_bag(20);
    sim.frame(&[Role::Accept], &[]);
    sim.wait(0.2);
    sim.go(Dir::Right);
    let out = sim.frame(&[Role::Back], &[]);
    assert_eq!(out.close, None);
    assert!(sim.pointer.was_cancelled() && sim.pointer.left.released);
    assert_eq!(sim.pointer.at, Some(Vec2::splat(23.0)));
    sim.frame(&[], &[Role::Back]);
    assert!(sim.tap(Role::Back).close.is_some());
}

#[test]
fn a_short_overlap_of_a_and_the_dpad_is_a_click_and_a_move() {
    let mut sim = open_bag(20);
    sim.frame(&[Role::Accept], &[]);
    sim.frame(&[Role::Move(Dir::Right)], &[]);
    assert!(sim.pointer.left.released && !sim.pointer.is_carrying());
    assert_eq!(sim.pointer.at, Some(Vec2::splat(23.0)));
    sim.idle();
    assert_eq!(sim.at(), "slot/1");
}

#[test]
fn a_press_of_a_picks_up_what_it_cannot_click() {
    let mut sim = open_bag(10);
    let mut parts = bag(10);
    for slot in &mut parts[..10] {
        slot.target = slot.target.clone().no_click();
    }
    sim.show("bag", parts);
    sim.idle();
    let picked_up = sim.frame(&[Role::Accept], &[]);
    assert!(picked_up.presses.is_empty());
    assert!(sim.pointer.is_carrying() && sim.pointer.left.pressed);
    assert_eq!(sim.pointer.at, Some(Vec2::splat(23.0)));
    sim.frame(&[], &[Role::Accept]);
    sim.wait(1.0);
    assert!(sim.pointer.is_carrying() && sim.pointer.left.down);
    assert_eq!(sim.go(Dir::Down), "slot/5");
    // The next press puts it down there, and lets go of nothing else.
    sim.frame(&[Role::Accept], &[]);
    assert!(sim.pointer.left.released && !sim.pointer.is_carrying());
    assert_eq!(sim.pointer.at, Some(Vec2::new(23.0, 73.0)));
    sim.frame(&[], &[Role::Accept]);
    assert_eq!(sim.pointer.left, Edge::default());

    // B puts it back where it was, and X uses nothing while it is carried.
    sim.tap(Role::Accept);
    sim.go(Dir::Up);
    sim.tap(Role::Second);
    assert_eq!(sim.pointer.right, Edge::default());
    let out = sim.frame(&[Role::Back], &[]);
    assert!(out.close.is_none() && sim.pointer.was_cancelled());
    assert_eq!(sim.pointer.at, Some(Vec2::new(23.0, 73.0)));

    // The button beside the slots is still clicked.
    sim.frame(&[], &[Role::Back]);
    sim.focus.go_to(TargetKey {
        window: "bag".into(),
        id: "sort".into(),
    });
    sim.idle();
    sim.frame(&[Role::Accept], &[]);
    assert!(sim.pointer.left.pressed && !sim.pointer.is_carrying());
}

#[test]
fn only_a_carried_item_reaches_the_quickbar() {
    let mut sim = open_bag(5);
    sim.windows
        .open(OpenWindow::new("quickbar").layer(Layer::Passive));
    let slot = MenuTarget::new("quickbar", "bar/1").drop_only();
    sim.show("quickbar", vec![part(slot, 0.0, 600.0, 40.0, 40.0)]);
    let mut parts = bag(5);
    parts.pop();
    sim.show("bag", parts);
    sim.idle();
    assert_eq!(sim.go(Dir::Down), "slot/0");
    sim.frame(&[Role::Accept], &[]);
    sim.wait(0.2);
    assert_eq!(sim.go(Dir::Down), "bar/1");
}

#[test]
fn combat_takes_the_gamepad_until_start() {
    let mut sim = open_bag(5);
    assert!(sim.idle().owns_pad);
    sim.context.in_combat = true;
    assert!(!sim.idle().owns_pad);
    assert!(!sim.tap(Role::Accept).owns_pad);
    assert!(sim.focus.waits_for_start());
    let out = sim.frame(&[Role::Start], &[]);
    assert!(out.owns_pad, "the game must not see this press");
    let out = sim.frame(&[], &[Role::Start]);
    assert!(out.owns_pad && !out.close_all);
    assert!(sim.tap(Role::Move(Dir::Right)).owns_pad);
    assert_eq!(sim.at(), "slot/1");
}

#[test]
fn a_reward_that_comes_up_in_a_fight_does_not_take_the_gamepad() {
    let reward = || {
        let mut window = OpenWindow::new("reward");
        window.opens_itself = true;
        window
    };
    for bag_is_open in [true, false] {
        let mut sim = if bag_is_open {
            open_bag(5)
        } else {
            Sim::default()
        };
        sim.context.in_combat = true;
        sim.idle();
        sim.windows.open(reward());
        sim.idle();
        assert!(!sim.idle().owns_pad);
        assert!(sim.frame(&[Role::Start], &[]).owns_pad);
    }
    // Without a fight it has the gamepad at once.
    let mut sim = Sim::default();
    sim.windows.open(reward());
    sim.idle();
    assert!(sim.idle().owns_pad);
}

#[test]
fn the_focus_passes_over_a_movie_part_that_a_frame_hides() {
    let mut sim = Sim::with(&["mail"]);
    let column = ["a", "b", "c"].into_iter().enumerate();
    let parts = column.map(|(i, id)| button("mail", id, 0.0, i as f32 * 50.0));
    sim.show("mail", parts.collect());
    sim.wake();
    assert_eq!(sim.at(), "a");
    // The frame covers only "b". Nothing in it can have the focus.
    let hidden = Rect::new(0.0, 45.0, 200.0, 95.0);
    let frame = OpenWindow::new("frame").layer(Layer::Passive);
    sim.windows.open(frame.rect(Some(hidden)));
    sim.idle();
    assert_eq!(sim.go(Dir::Down), "c");
    assert!(sim.pointer.on_movie);
}

#[test]
fn a_question_keeps_the_gamepad_in_combat() {
    let mut sim = open_bag(5);
    sim.windows.open(OpenWindow::question("ask"));
    sim.idle();
    sim.context.in_combat = true;
    assert!(sim.idle().owns_pad);
    sim.windows.close("ask");
    assert!(!sim.idle().owns_pad);
}

#[test]
fn the_menus_stand_back_for_other_readers() {
    let mut sim = open_bag(5);
    sim.context.other_reader = Some(Reader::Screen);
    let out = sim.tap(Role::Back);
    assert!(!out.owns_pad && out.close.is_none());
    sim.context.other_reader = None;
    sim.windows.open(OpenWindow::new("bench").reads_pad());
    assert!(!sim.idle().owns_pad);
    // The Escape menu above the workbench has the gamepad again.
    sim.windows
        .open(OpenWindow::new("escape").layer(Layer::Over));
    assert!(sim.idle().owns_pad);
    sim.settings.enabled = false;
    assert!(!sim.idle().owns_pad);
}

/// Steam can show the game a gamepad of its own while the player's gamepad
/// reports as well. Steam's own then does the same a little later.
#[test]
fn a_press_that_two_gamepads_report_acts_once() {
    let (mut real, mut steams) = (Gamepad::default(), Gamepad::default());
    let clear = |pad: &mut Gamepad| pad.digital_mut().clear();
    let settings = MenuFocusSettings::default();
    let read = |real: &Gamepad, steams: &Gamepad| MenuPad::read([real, steams], &settings);

    real.digital_mut().press(GamepadButton::East);
    assert_eq!(read(&real, &steams).pressed, [Role::Back]);
    clear(&mut real);
    steams.digital_mut().press(GamepadButton::East);
    let copy = read(&real, &steams);
    assert!(copy.pressed.is_empty(), "{copy:?}");
    clear(&mut steams);
    real.digital_mut().release(GamepadButton::East);
    let first_up = read(&real, &steams);
    assert!(first_up.released.is_empty(), "Steam's own still holds it");
    clear(&mut real);
    steams.digital_mut().release(GamepadButton::East);
    assert_eq!(read(&real, &steams).released, [Role::Back]);
    clear(&mut steams);

    // Both in the same frame.
    for pad in [&mut real, &mut steams] {
        pad.digital_mut().press(GamepadButton::RightTrigger);
    }
    assert_eq!(read(&real, &steams).pressed, [Role::Tab(1)]);
}

#[test]
fn start_tells_a_tap_from_a_hold() {
    let mut start = StartButton::default();
    start.begin(false);
    let hold = input::HOLD_SECONDS;
    assert_eq!(start.step(true, 0.1, hold), Some(StartPress::Tap));
    start.begin(false);
    assert_eq!(start.step(false, 0.2, hold), None);
    assert_eq!(start.step(false, 0.2, hold), Some(StartPress::Hold));
    assert_eq!(start.step(true, 0.1, hold), None);
    // The player can choose a shorter time.
    start.begin(false);
    assert_eq!(start.step(false, 0.2, 0.15), Some(StartPress::Hold));
    // The release of a press that the game saw.
    assert_eq!(StartButton::default().step(true, 0.1, hold), None);
}

#[test]
fn the_ring_opens_with_the_buttons_the_player_chose() {
    use GamepadButton as G;
    let mut sim = open_bag(5);
    let ring = vec![MenuAct::Ring];
    let none = Vec::new();
    // Start keeps its tap, and Select does nothing here.
    assert_eq!(sim.hold(G::Start, 0.1), (none.clone(), true));
    assert_eq!(sim.hold(G::Start, 0.5), (ring.clone(), false));
    assert_eq!(sim.hold(G::Select, 0.5), (none.clone(), false));

    let on = |button, hold| RingButton {
        button,
        when: Modifiers::NONE,
        hold,
    };
    // Held, because Select does something else in the game when it is tapped.
    sim.settings.ring_buttons = vec![on(PadButton::Select, true)];
    assert_eq!(sim.hold(G::Select, 0.1), (none.clone(), false));
    assert_eq!(sim.hold(G::Select, 0.5), (ring.clone(), false));
    // Start has nothing to tell apart any more.
    assert_eq!(sim.hold(G::Start, 0.5), (none.clone(), true));

    // A button that does nothing else opens it at once.
    sim.settings.ring_buttons = vec![on(PadButton::LeftStick, false)];
    assert_eq!(sim.hold(G::LeftThumb, 0.02), (ring.clone(), false));
    sim.settings.ring_buttons = vec![on(PadButton::Start, false)];
    assert_eq!(sim.hold(G::Start, 0.02), (ring, false));

    // The buttons that do something in windows never open it there, and
    // neither does a button that needs LB or RB.
    let mut with_lb = on(PadButton::Select, false);
    with_lb.when = Modifiers::LB;
    sim.settings.ring_buttons = vec![on(PadButton::North, true), with_lb];
    for button in [G::North, G::Select] {
        assert_eq!(sim.hold(button, 0.5).0, none);
    }
}

#[test]
fn a_small_mouse_movement_does_not_take_over() {
    let mut switch = DeviceSwitch::default();
    switch.step(Vec2::ZERO, false, true, FRAME);
    assert_eq!(switch.device, MenuDevice::Pad);
    for _ in 0..10 {
        switch.step(Vec2::new(5.0, 0.0), false, false, FRAME);
        switch.step(Vec2::ZERO, false, false, 0.5);
    }
    assert_eq!(switch.device, MenuDevice::Pad);
    for _ in 0..3 {
        switch.step(Vec2::new(5.0, 0.0), false, false, FRAME);
    }
    assert_eq!(switch.device, MenuDevice::Mouse);
}

#[test]
fn the_mouse_hides_the_focus_and_a_button_brings_it_back() {
    let mut sim = open_bag(5);
    sim.go(Dir::Right);
    sim.run(MenuPad::default(), Vec2::new(40.0, 0.0));
    assert!(!sim.focus.is_shown() && !sim.pointer.is_pad());
    sim.frame(&[Role::Accept], &[]);
    assert!(sim.focus.is_shown());
    assert_eq!(sim.at(), "slot/1");
    assert!(!sim.pointer.left.pressed, "the first press only wakes");
}

#[test]
fn a_target_out_of_view_is_scrolled_to() {
    let mut sim = Sim::with(&["list"]);
    let clip = Rect::new(0.0, 0.0, 200.0, 70.0);
    let parts = (0..3)
        .map(|i| Reported {
            clip: Some(clip),
            ..button("list", &format!("row/{i}"), 0.0, i as f32 * 40.0)
        })
        .collect();
    sim.show("list", parts);
    sim.wake();
    sim.go(Dir::Down);
    let out = sim.tap(Role::Move(Dir::Down));
    let ScrollBy::IntoView { target, by } = &out.scrolls[0].by else {
        panic!("{out:?}");
    };
    assert_eq!(target.as_str(), "row/2");
    assert_eq!(*by, Vec2::new(0.0, -40.0));
    // It is not under the pointer yet, so A waits.
    sim.frame(&[Role::Accept], &[]);
    assert!(!sim.pointer.left.pressed);
}

#[test]
fn start_closes_every_window_but_a_question() {
    let mut windows = MenuWindows::default();
    for id in ["map", "bag"] {
        windows.open(OpenWindow::new(id));
    }
    windows.update(Vec::new());
    windows.update(Vec::new());
    let mut closing = Closing::default();
    closing.all = true;
    assert_eq!(closing.step(&windows, FRAME).unwrap().as_str(), "bag");
    assert_eq!(closing.step(&windows, FRAME), None);
    windows.close("bag");
    windows.update(Vec::new());
    assert_eq!(closing.step(&windows, FRAME).unwrap().as_str(), "map");
    windows.close("map");
    windows.open(OpenWindow::question("ask"));
    windows.update(Vec::new());
    assert_eq!(closing.step(&windows, FRAME), None);
    assert!(!closing.all);
}

#[test]
fn start_asks_a_window_with_pages_again_until_it_gives_up() {
    let mut windows = MenuWindows::default();
    windows.open(OpenWindow::new("galaxy"));
    windows.update(Vec::new());
    windows.update(Vec::new());
    let mut closing = Closing::default();
    closing.all = true;
    let mut asked = 0;
    for _ in 0..600 {
        asked += usize::from(closing.step(&windows, FRAME).is_some());
    }
    assert_eq!(asked, 4);
    assert!(!closing.all);
}

/// How often the button was seen pressed.
#[derive(Resource, Default)]
struct Presses(usize, usize);

fn count(changed: Query<&Interaction, Changed<Interaction>>, mut seen: ResMut<Presses>) {
    for interaction in &changed {
        match interaction {
            Interaction::Pressed => seen.0 += 1,
            Interaction::Hovered => seen.1 += 1,
            Interaction::None => {}
        }
    }
}

/// What Bevy's mouse check does to a lit button that the mouse is not over.
fn mouse_elsewhere(mut nodes: Query<&mut Interaction>) {
    for mut interaction in &mut nodes {
        if *interaction == Interaction::Hovered {
            *interaction = Interaction::None;
        }
    }
}

#[test]
fn a_press_reaches_a_bevy_button_once() {
    let mut app = App::new();
    app.init_resource::<MenuPointer>()
        .init_resource::<KeptInteractions>()
        .init_resource::<Presses>()
        .add_systems(
            PreUpdate,
            (keep_interactions, mouse_elsewhere, set_interactions).chain(),
        )
        .add_systems(Update, count);
    let button = app.world_mut().spawn(Interaction::None).id();
    let other = app.world_mut().spawn(Interaction::None).id();
    let mut run = |change: &dyn Fn(&mut MenuPointer), frames: usize| {
        for i in 0..frames {
            let mut pointer = app.world_mut().resource_mut::<MenuPointer>();
            pointer.next_frame();
            if i == 0 {
                change(&mut pointer);
            }
            app.update();
        }
        let world = app.world();
        let state = |e: Entity| *world.entity(e).get::<Interaction>().unwrap();
        let seen = world.resource::<Presses>();
        (state(button), state(other), seen.0, seen.1)
    };
    use Interaction as I;
    let on = |p: &mut MenuPointer| (p.pad, p.node) = (true, Some(button));
    assert_eq!(run(&on, 5), (I::Hovered, I::None, 0, 1));
    assert_eq!(run(&|p| p.left.press(), 5), (I::Pressed, I::None, 1, 1));
    // The pointer leaves with the button held, as in a drag.
    let away = |p: &mut MenuPointer| p.node = Some(other);
    assert_eq!(run(&away, 5), (I::Pressed, I::Hovered, 1, 2));
    assert_eq!(run(&|p| p.left.release(), 5), (I::None, I::Hovered, 1, 2));
    assert_eq!(run(&|p| p.pad = false, 5), (I::None, I::None, 1, 2));
}

#[test]
fn the_helpers_return_the_mouse_until_the_gamepad_has_the_pointer() {
    let mut mouse = ButtonInput::<MouseButton>::default();
    mouse.press(MouseButton::Left);
    let mut window = Window::default();
    window.resolution.set_scale_factor(2.0);
    window.set_physical_cursor_position(Some(bevy::math::DVec2::new(20.0, 40.0)));
    let mut pointer = MenuPointer::default();
    assert!(pointer.just_pressed(&mouse, MouseButton::Left));
    assert_eq!(
        pointer.cursor_physical(&window),
        Some(Vec2::new(20.0, 40.0))
    );
    (pointer.pad, pointer.at) = (true, Some(Vec2::new(100.0, 60.0)));
    assert!(!pointer.pressed(&mouse, MouseButton::Left));
    assert_eq!(
        pointer.cursor_physical(&window),
        Some(Vec2::new(100.0, 60.0))
    );
    assert_eq!(pointer.cursor_logical(&window), Some(Vec2::new(50.0, 30.0)));
}
