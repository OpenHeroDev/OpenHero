//! The small bar in the top edge of a window, left of its close button. It
//! sizes that window alone, and the window keeps the size.
//!
//! OpenHero's own windows have one ([`RustWindowFrames::sizable`]), and so have
//! the windows that SWTOR's movie draws ([`flash_hud::SizedWindow`]). All bars
//! are drawn here, over the windows, so that both kinds look and work alike.
//! The Escape menu has none, and hides those of the windows behind it.
//!
//! With a gamepad, a bar is a part of its window like any other. Left and right
//! on the D-pad move its knob from stop to stop.

use bevy::prelude::*;
use bevy::ui::FocusPolicy;
use bevy::window::PrimaryWindow;
use input::options::{MENU_SCALE_MAX, MENU_SCALE_MIN, Menu, WantedSize};

use super::retail_ui::{Part, PointerState, RetailControl, RetailPart, TEXT, VALUE};
use super::window_frame::RustWindowFrames;
use super::{GameUiFont, Overlay, ui_theme};
use crate::menu_focus::{Axis, MenuAct, MenuHand, MenuPress, MenuTarget, movie_window_id};

/// What a size bar goes over. A size of 1 is 100%.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SizeRange {
    /// The size the window has.
    pub now: f32,
    /// The one it has while the player gives it none of its own.
    pub usual: f32,
    /// The least it can have, and the most the screen has room for.
    pub least: f32,
    pub most: f32,
    /// The pixels that a unit of the window takes at 100%.
    base: f32,
}

/// From one stop of the bar to the next.
const STEP: f32 = 0.05;

impl SizeRange {
    /// `base` is the number of pixels that a unit of the window takes at 100%,
    /// and `room` the number the screen has room for. The window can be read
    /// down to `smallest` pixels.
    pub(crate) fn new(wanted: WantedSize, base: f32, room: f32, smallest: f32) -> Self {
        let most = (room / base).min(MENU_SCALE_MAX as f32 / 100.0);
        let least = (smallest / base)
            .max(MENU_SCALE_MIN as f32 / 100.0)
            .min(most);
        Self {
            now: wanted.now.clamp(least, most),
            usual: wanted.usual.clamp(least, most),
            least,
            most,
            base,
        }
    }

    /// The pixels that a unit of the window takes.
    pub(crate) fn pixels(self) -> f32 {
        self.now * self.base
    }

    /// Whether this screen leaves anything to choose.
    fn is_wide(self) -> bool {
        self.most - self.least > 0.04
    }

    /// Where a size is on the bar, from 0 at its left end to 1 at its right.
    fn part(self, size: f32) -> f32 {
        ((size - self.least) / (self.most - self.least).max(0.001)).clamp(0.0, 1.0)
    }

    /// The size at a place on the bar. The bar stops at every 5%, at its two
    /// ends and at the usual size.
    fn at(self, part: f32) -> f32 {
        let size = self.least + part.clamp(0.0, 1.0) * (self.most - self.least);
        let step = ((size / STEP).round() * STEP).clamp(self.least, self.most);
        let far = |stop: f32| (stop - size).abs();
        [self.usual, self.least, self.most, step]
            .into_iter()
            .reduce(|a, b| if far(b) < far(a) { b } else { a })
            .unwrap_or(size)
    }

    /// The next stop above a size, or below it. It stays at the ends.
    fn beside(self, size: f32, up: bool) -> f32 {
        let far = |stop: f32| if up { stop - size } else { size - stop };
        let steps = (size / STEP).round();
        [-1.0, 0.0, 1.0]
            .map(|by| (steps + by) * STEP)
            .into_iter()
            .chain([self.usual, self.least, self.most])
            .filter(|stop| (self.least..=self.most).contains(stop) && far(*stop) > 0.001)
            .reduce(|a, b| if far(b) < far(a) { b } else { a })
            .unwrap_or(size)
    }

    /// What the window keeps for a size, in percent. The usual size is none of
    /// its own, so that it goes on following the size of all windows.
    fn own(self, size: f32) -> Option<u32> {
        if (size - self.usual).abs() < 0.001 {
            None
        } else if size >= self.most {
            // Rounded down, it would leave a sliver of the screen free.
            Some((size * 100.0 - 0.01).ceil() as u32)
        } else {
            Some((size * 100.0).round() as u32)
        }
    }
}

// All lengths are in logical pixels, like those of the window frames.

/// The place that takes the mouse. It is higher than what is drawn, because the
/// bar has to be easy to hit on a small screen.
const BAR: Vec2 = Vec2::new(120.0, 26.0);
const DRAWN_HEIGHT: f32 = 14.0;
/// The line the knob moves on, by its left end and its length.
const TRACK_LEFT: f32 = 10.0;
const TRACK: f32 = 100.0;
const KNOB: f32 = 12.0;
/// From the bar to the close button beside it.
const GAP: f32 = 3.0;
/// The close button of OpenHero's frames: from the frame's right edge to its
/// left one, and from the frame's top to its middle.
const CLOSE_LEFT: f32 = 49.0;
const CLOSE_MIDDLE: f32 = 21.0;

/// The left top corner of the bar beside a close button that begins at `left`
/// and has its middle at height `middle`.
fn beside(left: f32, middle: f32) -> Vec2 {
    Vec2::new(
        (left - GAP - BAR.x).max(0.0),
        (middle - BAR.y * 0.5).max(0.0),
    )
    .round()
}

/// A bar that is on the screen now.
struct Bar {
    window: String,
    /// The movie draws the window.
    of_movie: bool,
    range: SizeRange,
    at: Vec2,
    z: i32,
}

/// The bar's name among the parts of its window.
const TARGET: &str = "size_bar";

impl Bar {
    /// What the menu focus calls the window.
    fn window_id(&self) -> &str {
        if self.of_movie {
            movie_window_id(&self.window)
        } else {
            &self.window
        }
    }

    fn target(&self) -> MenuTarget {
        MenuTarget::new(self.window_id(), TARGET)
            .in_list("frame")
            .adjust(Axis::Across)
            .aside()
    }
}

/// A bar that the D-pad moved a moment ago.
struct Stepped {
    window: String,
    of_movie: bool,
    size: f32,
    /// How long it has been left alone, in seconds.
    rest: f32,
}

/// How long the player has to leave a bar alone before the size is saved, in
/// seconds.
const REST: f32 = 0.6;

/// The bar the player has taken hold of.
struct Drag {
    window: String,
    of_movie: bool,
    range: SizeRange,
    /// Where on the screen the mouse took it, and where on the bar that is.
    /// The window can move the bar away from the mouse as it grows.
    from: f32,
    part: f32,
    size: f32,
}

impl Drag {
    /// Takes hold of a bar at `mouse`. The knob is taken as it is, and beside it
    /// the bar jumps to the mouse.
    fn begin(bar: &Bar, mouse: f32) -> Self {
        let knob = bar.range.part(bar.range.now);
        let on_bar = (mouse - bar.at.x - TRACK_LEFT) / TRACK;
        let on_knob = (on_bar - knob).abs() * TRACK <= KNOB * 0.75;
        Self {
            window: bar.window.clone(),
            of_movie: bar.of_movie,
            range: bar.range,
            from: mouse,
            part: if on_knob {
                knob
            } else {
                on_bar.clamp(0.0, 1.0)
            },
            size: bar.range.now,
        }
    }

    fn size_for(&self, mouse: f32) -> f32 {
        self.range.at(self.part + (mouse - self.from) / TRACK)
    }
}

#[derive(Resource, Default)]
pub(crate) struct SizeBars {
    drag: Option<Drag>,
    stepped: Option<Stepped>,
    places: Vec<Rect>,
}

impl SizeBars {
    /// Whether the mouse is on a bar or holds one. Neither the movie nor the
    /// game gets it then.
    pub(super) fn has_mouse(&self, at: Option<Vec2>) -> bool {
        self.drag.is_some() || at.is_some_and(|at| self.places.iter().any(|p| p.contains(at)))
    }
}

#[derive(Component)]
pub(super) struct SizeBar {
    window: String,
    was: Interaction,
    drawn: Option<Drawn>,
}

/// What of a bar is drawn: it is made anew when this changes.
#[derive(Clone, Copy, PartialEq)]
struct Drawn {
    part: f32,
    usual: f32,
    percent: Option<u32>,
    /// What the mouse or the gamepad does with the bar.
    pointer: PointerState,
    inv_ui: f32,
}

/// The sizes the movie's windows are to have.
pub(super) fn movie_sizes(menu: &Menu) -> flash_hud::WindowSizes {
    flash_hud::WindowSizes {
        all: (menu.gameplay.menu_scale != 0)
            .then(|| (menu.menu_scale_value() * 100.0).round() as u32),
        own: menu
            .window_sizes
            .iter()
            .map(|(window, percent)| (window.to_string(), percent))
            .collect(),
    }
}

/// The bars of the windows that are open.
fn bars_now(
    frames: &RustWindowFrames,
    overlay: &Overlay,
    game: &crate::Game,
    window: &Window,
) -> Vec<Bar> {
    if !game.menu.gameplay.window_size_bars
        || !overlay.shown
        || game.hud_out_of_sight()
        || overlay.modal_open()
    {
        return Vec::new();
    }
    let mut now: Vec<Bar> = Vec::new();
    if game.talk.is_none() {
        // From the pixels of the movie's picture to those of the window.
        let to_window = Vec2::new(
            window.width() / overlay.size.0.max(1) as f32,
            window.height() / overlay.size.1.max(1) as f32,
        );
        now.extend(overlay.thread.sized_windows().iter().map(|w| {
            let [left, top, _, bottom] = w.close.map(|n| n as f32);
            let wanted = WantedSize {
                now: w.now as f32,
                usual: w.usual as f32,
            };
            Bar {
                window: w.name.clone(),
                of_movie: true,
                range: SizeRange::new(wanted, 1.0, w.most as f32, 0.0),
                at: beside(left * to_window.x, (top + bottom) * 0.5 * to_window.y),
                // Over the movie and under every other window.
                z: 8,
            }
        }));
    }
    now.extend(frames.sizable().map(|w| {
        let [_, top, right, _] = w.rect;
        Bar {
            window: w.id.to_string(),
            of_movie: false,
            range: w.range,
            at: beside(right - CLOSE_LEFT, top + CLOSE_MIDDLE),
            z: frames.content_z_index(w.id),
        }
    }));
    now.retain(|bar| bar.range.is_wide());
    now
}

/// Gives a window the size that its bar shows.
fn give(game: &mut crate::Game, overlay: &Overlay, window: &str, of_movie: bool, own: Option<u32>) {
    if game.menu.window_sizes.set(window, own) && of_movie {
        overlay.thread.set_window_sizes(movie_sizes(&game.menu));
    }
}

/// Lets the player take hold of a bar, and sizes its window while it is dragged.
/// The D-pad moves the bar that has the focus.
#[allow(clippy::too_many_arguments)]
pub(super) fn drag(
    mut bars: ResMut<SizeBars>,
    mut frames: ResMut<RustWindowFrames>,
    overlay: Res<Overlay>,
    mut game: ResMut<crate::Game>,
    hand: MenuHand,
    mut presses: MessageReader<MenuPress>,
    time: Res<Time<Real>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut nodes: Query<(&mut SizeBar, &Interaction)>,
) {
    if !game.menu.gameplay.window_size_bars {
        let had_drag = bars.drag.take().is_some_and(|held| {
            if !held.of_movie {
                frames.set_sizing(None);
            }
            true
        });
        let had_step = bars.stepped.take().is_some_and(|stepped| {
            if !stepped.of_movie {
                frames.set_sizing(None);
            }
            true
        });
        if had_drag || had_step {
            crate::config::save_window_sizes(&mut game);
        }
        presses.clear();
        return;
    }
    let Ok(window) = windows.single() else {
        return;
    };
    let cursor = hand.cursor_logical();
    // A window can go while its bar is held, such as by a key.
    if let Some(held) = &bars.drag
        && (!hand.pressed(MouseButton::Left) || (!held.of_movie && !frames.is_open(&held.window)))
    {
        bars.drag = None;
        frames.set_sizing(None);
        crate::config::save_window_sizes(&mut game);
    }
    if let Some(stepped) = &mut bars.stepped {
        stepped.rest += time.delta_secs();
        let is_gone = !stepped.of_movie && !frames.is_open(&stepped.window);
        if stepped.rest >= REST || is_gone {
            bars.stepped = None;
            frames.set_sizing(None);
            crate::config::save_window_sizes(&mut game);
        }
    }
    for press in presses.read() {
        let MenuAct::Adjust(dir) = press.act else {
            continue;
        };
        if press.target != Some(TARGET.into()) || bars.drag.is_some() {
            continue;
        }
        let now = bars_now(&frames, &overlay, &game, window);
        let Some(bar) = now.iter().find(|b| press.is_for(b.window_id())) else {
            continue;
        };
        // The movie takes a moment to size its window, and the next press may
        // come before that.
        let last = bars.stepped.as_ref().filter(|s| s.window == bar.window);
        let from = last.map_or(bar.range.now, |s| s.size);
        let size = bar.range.beside(from, dir.sign() > 0);
        if !bar.of_movie {
            frames.set_sizing(Some(&bar.window));
        }
        let own = bar.range.own(size);
        give(&mut game, &overlay, &bar.window, bar.of_movie, own);
        bars.stepped = Some(Stepped {
            window: bar.window.clone(),
            of_movie: bar.of_movie,
            size,
            rest: 0.0,
        });
    }
    for (mut node, interaction) in &mut nodes {
        let pressed = *interaction == Interaction::Pressed && node.was != Interaction::Pressed;
        node.was = *interaction;
        if !pressed || bars.drag.is_some() {
            continue;
        }
        let now = bars_now(&frames, &overlay, &game, window);
        let (Some(bar), Some(cursor)) = (now.iter().find(|b| b.window == node.window), cursor)
        else {
            continue;
        };
        bars.stepped = None;
        bars.drag = Some(Drag::begin(bar, cursor.x));
        if !bar.of_movie {
            frames.set_sizing(Some(&bar.window));
        }
    }
    let (Some(held), Some(cursor)) = (&mut bars.drag, cursor) else {
        return;
    };
    let size = held.size_for(cursor.x);
    if size != held.size {
        held.size = size;
        let own = held.range.own(size);
        give(&mut game, &overlay, &held.window, held.of_movie, own);
    }
}

/// Draws the bars where the windows are by now.
#[allow(clippy::too_many_arguments)]
pub(super) fn show(
    mut commands: Commands,
    mut bars: ResMut<SizeBars>,
    frames: Res<RustWindowFrames>,
    overlay: Res<Overlay>,
    game: Res<crate::Game>,
    windows: Query<&Window, With<PrimaryWindow>>,
    ui_scale: Res<UiScale>,
    font: Option<Res<GameUiFont>>,
    mut nodes: Query<(
        Entity,
        &mut SizeBar,
        &mut Node,
        &mut GlobalZIndex,
        &Interaction,
    )>,
) {
    let Ok(window) = windows.single() else {
        return;
    };
    let inv_ui = 1.0 / ui_scale.0.max(0.1);
    let now = bars_now(&frames, &overlay, &game, window);
    bars.places = now
        .iter()
        .map(|b| Rect::from_corners(b.at, b.at + BAR))
        .collect();
    let font = font.as_ref().and_then(|f| f.0.clone());
    let mut seen: Vec<&str> = Vec::new();
    for (entity, mut shown, mut node, mut z, interaction) in &mut nodes {
        let Some(bar) = now.iter().find(|b| b.window == shown.window) else {
            commands.entity(entity).despawn();
            continue;
        };
        seen.push(&bar.window);
        let place = place_of(bar, inv_ui);
        if (node.left, node.top, node.width) != (place.left, place.top, place.width) {
            *node = place;
        }
        z.set_if_neq(GlobalZIndex(bar.z));
        let held = bars.drag.as_ref().filter(|d| d.window == bar.window);
        let stepped = bars.stepped.as_ref().filter(|s| s.window == bar.window);
        let size = held
            .map(|d| d.size)
            .or(stepped.map(|s| s.size))
            .unwrap_or(bar.range.now);
        let drawn = Drawn {
            part: bar.range.part(size),
            usual: bar.range.part(bar.range.usual),
            percent: (held.is_some() || *interaction != Interaction::None)
                .then(|| (size * 100.0).round() as u32),
            pointer: match interaction {
                _ if held.is_some() => PointerState::Down,
                Interaction::Pressed => PointerState::Down,
                Interaction::Hovered => PointerState::Over,
                Interaction::None => PointerState::Up,
            },
            inv_ui,
        };
        if shown.drawn != Some(drawn) {
            shown.drawn = Some(drawn);
            commands
                .entity(entity)
                .despawn_children()
                .with_children(|p| draw(p, drawn, font.as_ref()));
        }
    }
    for bar in now.iter().filter(|b| !seen.contains(&b.window.as_str())) {
        commands.spawn((
            SizeBar {
                window: bar.window.clone(),
                was: Interaction::None,
                drawn: None,
            },
            place_of(bar, inv_ui),
            GlobalZIndex(bar.z),
            FocusPolicy::Block,
            Interaction::default(),
            bar.target(),
        ));
    }
}

fn place_of(bar: &Bar, inv_ui: f32) -> Node {
    Node {
        position_type: PositionType::Absolute,
        left: Val::Px(bar.at.x * inv_ui),
        top: Val::Px(bar.at.y * inv_ui),
        width: Val::Px(BAR.x * inv_ui),
        height: Val::Px(BAR.y * inv_ui),
        ..default()
    }
}

/// SWTOR's slider without its arrows, a notch at the usual size and, while the
/// mouse is on it, the size in percent.
fn draw(parent: &mut ChildSpawnerCommands, bar: Drawn, font: Option<&Handle<Font>>) {
    let px = |n: f32| Val::Px(n * bar.inv_ui);
    let block = |x: f32, width: f32, height: f32| Node {
        position_type: PositionType::Absolute,
        left: px(x),
        top: px((BAR.y - height) * 0.5),
        width: px(width),
        height: px(height),
        ..default()
    };
    // The bar is a little smaller than SWTOR's slider, and its art with it.
    let art = |part: Part, height: f32| {
        RetailPart::new(part, height / part.natural_size().y * bar.inv_ui)
    };
    // The bar itself takes the mouse, and the pieces show what it does.
    let state = RetailControl {
        pointer: Some(bar.pointer),
        ..default()
    };
    let knob = TRACK_LEFT + bar.part * TRACK;
    parent.spawn((
        block(0.0, BAR.x, DRAWN_HEIGHT),
        art(Part::SliderTrack, DRAWN_HEIGHT),
        state.clone(),
        BackgroundColor(ui_theme::INPUT_BG),
    ));
    parent.spawn((
        block(TRACK_LEFT + bar.usual * TRACK - 0.5, 1.0, 8.0),
        BackgroundColor(TEXT),
    ));
    parent.spawn((
        block(knob - KNOB * 0.5, KNOB, KNOB),
        art(Part::SliderKnob, KNOB),
        state,
        BackgroundColor(VALUE),
    ));
    let Some(percent) = bar.percent else {
        return;
    };
    parent
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                right: px(BAR.x + 4.0),
                top: px((BAR.y - 20.0) * 0.5),
                height: px(20.0),
                padding: UiRect::horizontal(px(8.0)),
                align_items: AlignItems::Center,
                ..default()
            },
            art(Part::TextInput, 20.0),
            BackgroundColor(ui_theme::INPUT_BG),
        ))
        .with_child((
            Text::new(format!("{percent}%")),
            ui_theme::text_font(font, 13.0 * bar.inv_ui),
            TextColor(VALUE),
            TextLayout::no_wrap(),
        ));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The inventory on a Steam Deck: there is room for nine tenths of it.
    fn deck(now: f32, usual: f32) -> SizeRange {
        SizeRange::new(WantedSize { now, usual }, 1.0, 0.93, 0.0)
    }

    #[test]
    fn no_window_grows_past_the_screen() {
        assert_eq!(deck(1.0, 1.0).now, 0.93);
        assert_eq!(deck(1.0, 1.0).usual, 0.93);
        assert_eq!(deck(0.2, 1.0).now, 0.5);
        // A high screen draws its windows larger, and has room for more.
        let high = SizeRange::new(1.0.into(), 1.8, 10.0, 0.0);
        assert_eq!((high.now, high.most), (1.0, 2.0));
        assert_eq!(high.pixels(), 1.8);
        // Too small a screen for any choice still has a window.
        let tiny = SizeRange::new(1.0.into(), 1.0, 0.3, 0.6);
        assert_eq!((tiny.now, tiny.least, tiny.most), (0.3, 0.3, 0.3));
        assert!(!tiny.is_wide());
    }

    #[test]
    fn the_bar_stops_at_its_ends_the_usual_size_and_every_five_percent() {
        let range = SizeRange::new(1.0.into(), 1.0, 1.32, 0.0);
        assert_eq!(range.at(0.0), 0.5);
        assert_eq!(range.at(-3.0), 0.5);
        assert_eq!(range.at(1.0), 1.32);
        assert_eq!(range.at(7.0), 1.32);
        for part in [0.13, 0.4, 0.66, 0.9] {
            let size = range.at(part) * 20.0;
            assert!((size - size.round()).abs() < 1e-3, "{size} at {part}");
        }
        let usual = SizeRange::new(0.87.into(), 1.0, 1.32, 0.0);
        assert_eq!(usual.at(usual.part(0.87)), 0.87);
        // Every stop is found again where it is drawn.
        for n in 0..=100 {
            let size = range.at(n as f32 / 100.0);
            assert!((range.at(range.part(size)) - size).abs() < 1e-3);
        }
    }

    #[test]
    fn the_dpad_goes_from_stop_to_stop() {
        let way = |range: SizeRange, from: f32, up: bool| {
            let mut stops = vec![from];
            loop {
                let last = stops[stops.len() - 1];
                let next = range.beside(last, up);
                if next == last {
                    return stops;
                }
                stops.push(next);
            }
        };
        let percent = |stops: Vec<f32>| -> Vec<u32> {
            let percent = |size: f32| (size * 100.0).round() as u32;
            stops.into_iter().map(percent).collect()
        };
        let range = deck(0.7, 0.78);
        let all = [50, 55, 60, 65, 70, 75, 78, 80, 85, 90, 93];
        assert_eq!(percent(way(range, range.least, true)), all);
        let mut back = percent(way(range, range.most, false));
        back.reverse();
        assert_eq!(back, all);
        // From a size between two stops it goes to the closer end of each side.
        assert_eq!(percent(way(range, 0.87, true)), [87, 90, 93]);
        assert_eq!(percent(way(range, 0.52, false)), [52, 50]);
    }

    #[test]
    fn the_marker_goes_to_the_bar_only_when_the_player_moves_it_there() {
        use super::super::window_frame::pad_tests::Pad;
        use crate::menu_focus::{Dir, Reported};
        let part = |target: MenuTarget, x: f32, y: f32, size: Vec2| Reported {
            target,
            rect: Rect::from_corners(Vec2::new(x, y), Vec2::new(x, y) + size),
            clip: None,
        };
        let shown = bar(deck(0.7, 0.8));
        let bar_part = part(shown.target(), shown.at.x, shown.at.y, BAR);
        let button = |id: &str, x: f32| {
            let size = Vec2::new(160.0, 30.0);
            part(MenuTarget::new("a", id), x, 60.0, size)
        };
        let mut parts = vec![
            bar_part.clone(),
            button("left", 20.0),
            button("right", 480.0),
        ];
        let mut pad = Pad::new("a", parts.clone());
        assert_eq!(pad.at(), Some("left".into()), "not the bar, which is above");
        assert_eq!(pad.go(&"right".into(), Dir::Up), Some(TARGET.into()));
        // These two size the window, and the marker stays.
        for dir in [Dir::Left, Dir::Right] {
            assert_eq!(pad.go(&TARGET.into(), dir), Some(TARGET.into()));
        }
        assert_eq!(pad.go(&TARGET.into(), Dir::Down), Some("right".into()));

        // The close button of OpenHero's own windows is beside it.
        let close = MenuTarget::new("a", "close").in_list("frame");
        parts.push(part(close, 623.0, 9.0, Vec2::splat(27.0)));
        let mut pad = Pad::new("a", parts);
        assert_eq!(pad.go(&"close".into(), Dir::Left), Some(TARGET.into()));

        // A window with nothing else still lets the player reach it.
        let mut pad = Pad::new("a", vec![bar_part]);
        assert_eq!(pad.at(), None);
        pad.tap(GamepadButton::DPadUp);
        assert_eq!(pad.at(), Some(TARGET.into()));
    }

    #[test]
    fn the_bar_belongs_to_the_window_as_the_menus_know_it() {
        let mut bar = bar(deck(0.8, 0.8));
        assert_eq!(bar.window_id(), "a");
        bar.of_movie = true;
        assert_eq!(bar.window_id(), "a");
        bar.window = "LogWindow".into();
        assert_eq!(bar.window_id(), crate::menu_focus::ids::MISSION_LOG);
    }

    #[test]
    fn a_window_back_at_the_usual_size_follows_the_others_again() {
        let range = deck(0.7, 0.8);
        assert_eq!(range.own(0.7), Some(70));
        assert_eq!(range.own(0.8), None);
        // As large as it gets: the size kept is not below the room there is.
        assert_eq!(range.own(range.most), Some(93));
        let odd = SizeRange::new(1.0.into(), 1.0, 1.2183, 0.0);
        assert_eq!(odd.own(odd.most), Some(122));
        // All windows are larger than fits here, so that is the usual size.
        let large = deck(0.7, 1.3);
        assert_eq!(large.own(large.most), None);
    }

    fn bar(range: SizeRange) -> Bar {
        Bar {
            window: "a".into(),
            of_movie: false,
            range,
            at: Vec2::new(500.0, 10.0),
            z: 10,
        }
    }

    #[test]
    fn the_bar_follows_the_mouse_from_where_it_was_taken() {
        let range = SizeRange::new(1.0.into(), 1.0, 1.5, 0.0);
        let bar = bar(range);
        // The knob is in the middle. Taken a little beside that, it stays.
        let knob = bar.at.x + TRACK_LEFT + TRACK * 0.5;
        let drag = Drag::begin(&bar, knob + 4.0);
        assert_eq!(drag.size_for(knob + 4.0), 1.0);
        assert_eq!(drag.size_for(knob + 4.0 + TRACK * 0.5), 1.5);
        assert_eq!(drag.size_for(knob + 4.0 - TRACK), 0.5);
        assert!((drag.size_for(knob + 4.0 - TRACK * 0.1) - 0.9).abs() < 1e-4);
        // Beside the knob the bar jumps to the mouse.
        let far = bar.at.x + TRACK_LEFT + TRACK * 0.2;
        assert!((Drag::begin(&bar, far).size_for(far) - 0.7).abs() < 1e-4);
        let end = bar.at.x + BAR.x;
        assert_eq!(Drag::begin(&bar, end).size_for(end), 1.5);
    }

    #[test]
    fn a_bar_has_the_mouse_on_it_and_while_it_is_held() {
        let mut bars = SizeBars::default();
        let at = beside(1000.0, 30.0);
        bars.places = vec![Rect::from_corners(at, at + BAR)];
        assert!(bars.has_mouse(Some(Vec2::new(990.0, 30.0))));
        assert!(!bars.has_mouse(Some(Vec2::new(1005.0, 30.0))), "the X");
        assert!(!bars.has_mouse(None));
        bars.drag = Some(Drag::begin(&bar(deck(0.8, 0.8)), 520.0));
        assert!(bars.has_mouse(None));
    }

    #[test]
    fn the_knob_is_drawn_where_the_mouse_takes_it() {
        use super::super::window_frame::pad_tests::drawn;

        for (part, lit) in [(0.0, false), (0.35, true), (1.0, true)] {
            let inv_ui = 0.5;
            let bar = Drawn {
                part,
                usual: 0.5,
                percent: lit.then_some(100),
                pointer: PointerState::Over,
                inv_ui,
            };
            let mut app = drawn(UVec2::new(400, 100), |commands| {
                commands
                    .spawn(Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(200.0),
                        width: Val::Px(BAR.x * inv_ui),
                        height: Val::Px(BAR.y * inv_ui),
                        ..default()
                    })
                    .with_children(|p| draw(p, bar, None));
            });
            let world = app.world_mut();
            let pieces: Vec<(Part, Node, Option<PointerState>)> = world
                .query::<(&RetailPart, &Node, Option<&RetailControl>)>()
                .iter(world)
                .map(|(art, node, state)| (art.part, node.clone(), state.and_then(|s| s.pointer)))
                .collect();
            let find = |part: Part| pieces.iter().find(|piece| piece.0 == part);
            let (_, track, state) = find(Part::SliderTrack).expect("the track");
            assert_eq!(track.width, Val::Px(BAR.x * inv_ui));
            assert_eq!(*state, Some(PointerState::Over));
            let (_, knob, state) = find(Part::SliderKnob).expect("the knob");
            let middle = (TRACK_LEFT + part * TRACK) * inv_ui;
            let Val::Px(left) = knob.left else {
                panic!("{:?}", knob.left);
            };
            assert!((left + KNOB * 0.5 * inv_ui - middle).abs() < 1e-3);
            assert_eq!(*state, Some(PointerState::Over));
            assert_eq!(find(Part::TextInput).is_some(), lit);
        }
    }

    /// Draws the bar in the top edge of a window to a picture without the game:
    /// to look at, not to pass or fail. The window's frame and the bar are the
    /// game's art, so plain colours stand for them.
    ///
    /// `BAR_OUT=<folder> cargo test -p openhero bar_pictures -- --ignored`
    #[test]
    #[ignore = "draws pictures; needs a graphics driver"]
    fn bar_pictures() {
        use bevy::render::render_resource::{TextureFormat, TextureUsages};
        use bevy::render::view::screenshot::{Screenshot, save_to_disk};

        let out = std::env::var("BAR_OUT").expect("BAR_OUT");
        let mut app = App::new();
        #[cfg(target_os = "linux")]
        crate::insert_dlss_project_id(&mut app);
        app.add_plugins(
            DefaultPlugins
                .set(bevy::window::WindowPlugin {
                    primary_window: None,
                    exit_condition: bevy::window::ExitCondition::DontExit,
                    ..default()
                })
                .disable::<bevy::winit::WinitPlugin>()
                .disable::<bevy::log::LogPlugin>(),
        );
        let font = std::env::var("BAR_FONT").ok().map(|path| {
            let font = Font::from_bytes(std::fs::read(path).expect("the font"));
            app.world_mut().resource_mut::<Assets<Font>>().add(font)
        });
        let mut image = Image::new_target_texture(620, 330, TextureFormat::Rgba8UnormSrgb, None);
        image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
        let image = app.world_mut().resource_mut::<Assets<Image>>().add(image);
        app.world_mut().spawn((
            Camera2d,
            bevy::camera::RenderTarget::Image(image.clone().into()),
            IsDefaultUiCamera,
        ));
        let node = |x: f32, y: f32, w: f32, h: f32| Node {
            position_type: PositionType::Absolute,
            left: Val::Px(x),
            top: Val::Px(y),
            width: Val::Px(w),
            height: Val::Px(h),
            ..default()
        };
        let range = SizeRange::new(1.0.into(), 1.0, 1.35, 0.0);
        for (n, (size, held)) in [(1.0, false), (0.75, true), (1.35, true)]
            .into_iter()
            .enumerate()
        {
            let top = 10.0 + 105.0 * n as f32;
            let (left, right) = (20.0, 600.0);
            app.world_mut().spawn((
                node(left, top, right - left, 95.0),
                BackgroundColor(Color::srgb(0.10, 0.33, 0.50)),
            ));
            app.world_mut().spawn((
                node(left + 10.0, top + 28.0, right - left - 40.0, 46.0),
                BackgroundColor(Color::srgb(0.01, 0.03, 0.05)),
                GlobalZIndex(1),
            ));
            app.world_mut().spawn((
                node(right - CLOSE_LEFT + 5.0, top + 8.0, 27.0, 27.0),
                BackgroundColor(Color::srgb(0.03, 0.12, 0.20)),
                GlobalZIndex(1),
            ));
            let bar = Bar {
                window: String::new(),
                of_movie: false,
                range,
                at: beside(right - CLOSE_LEFT, top + CLOSE_MIDDLE),
                z: 2,
            };
            let drawn = Drawn {
                part: range.part(size),
                usual: range.part(range.usual),
                percent: held.then(|| (size * 100.0).round() as u32),
                pointer: if held {
                    PointerState::Down
                } else {
                    PointerState::Up
                },
                inv_ui: 1.0,
            };
            let font = font.clone();
            let at = place_of(&bar, 1.0);
            app.add_systems(Startup, move |mut commands: Commands| {
                commands
                    .spawn((at.clone(), GlobalZIndex(2)))
                    .with_children(|p| draw(p, drawn, font.as_ref()));
            });
        }
        app.finish();
        app.cleanup();
        for _ in 0..30 {
            app.update();
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        app.world_mut()
            .spawn(Screenshot::image(image))
            .observe(save_to_disk(format!("{out}/size_bar.png")));
        for _ in 0..12 {
            app.update();
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
    }
}
