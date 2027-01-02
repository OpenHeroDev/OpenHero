//! What the player sees of the menu focus: the marker around the target, the
//! hint bar with what the buttons do, and the shared list of options.
//!
//! # Where the hint bar stands
//!
//! The bar is no wider than its text. It stands in the middle of the screen's
//! lower edge, with a small gap. If it would cover buttons of the window with
//! the focus there, it goes to the lower left corner, the lower right corner
//! or the middle of the upper edge, whichever covers the least of them. It
//! keeps its place until the window or its tab changes, unless it covers
//! something and another place is better.
//!
//! In a conversation it stands in the lower left corner, because the replies
//! are in the middle. No window is open there, and the conversation reads the
//! gamepad itself.
//!
//! # The list of options
//!
//! Y opens it for [`MenuAct::Options`] without `own`. The windows say what is
//! in it and do what the player chooses. This file only shows it. It is a
//! window of [`Layer::List`], so the focus goes into it and B leaves it.

use bevy::prelude::*;
use bevy::ui::{ComputedNode, FocusPolicy};
use bevy::window::PrimaryWindow;
use input::PadButton as P;
use input::options::WindowRingStyle;

use super::ring::{RING_ID, WindowRing};
use super::symbols::{self, Family, PadSymbols, Role, Symbol};
use super::wheel_edit::{Editing, WheelEdit};
use super::windows::Closing;
use super::{
    Closer, Label, Layer, LiveTarget, MenuAct, MenuContext, MenuDevice, MenuFocus,
    MenuFocusSettings, MenuPointer, MenuPress, MenuTarget, MenuTargets, MenuWindows, Name,
    OpenWindow, Reader, TargetId, TargetKey, WindowId, WindowTraits, ids,
};
use crate::flash::inventory_ui::PlayerInventory;
use crate::flash::retail_ui::{
    HEADING, Part, RetailControl, RetailLabel, RetailPart, SIZE_BODY, TEXT,
};
use crate::flash::vendor::VendorSession;
use crate::flash::{
    Feed, FlashSet, GameUiFont, GameUiFontBold, Overlay, game_windows, sheet_ui, ui_theme,
};

/// The list's name among the windows.
pub(crate) const OPTIONS_ID: &str = "openhero_options";

/// Over every window, the highest of which is at 35.
const LIST_LAYER: i32 = 40;
const MARKER_LAYER: i32 = 60;
const BAR_LAYER: i32 = 61;

pub(crate) struct HintsPlugin;

impl Plugin for HintsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<OptionList>()
            .add_systems(Update, (mark, show_bar).run_if(resource_exists::<UiScale>))
            .add_systems(
                Update,
                options
                    // The windows have had this frame's press by then.
                    .after(FlashSet)
                    .run_if(resource_exists::<UiScale>)
                    .run_if(resource_exists::<sheet_ui::SheetState>)
                    .run_if(resource_exists::<PlayerInventory>)
                    .run_if(resource_exists::<Feed>)
                    .run_if(resource_exists::<VendorSession>),
            );
    }
}

/// The screen and its units.
#[derive(bevy::ecs::system::SystemParam)]
struct Screen<'w, 's> {
    windows: Query<'w, 's, &'static Window, With<PrimaryWindow>>,
    ui_scale: Res<'w, UiScale>,
    game: Option<Res<'w, crate::Game>>,
}

impl Screen<'_, '_> {
    /// The size in physical pixels, and how many of them one pixel of
    /// [`Val::Px`] is.
    fn size(&self) -> Option<(Vec2, f32)> {
        let window = self.windows.single().ok()?;
        let size = Vec2::new(
            window.physical_width() as f32,
            window.physical_height() as f32,
        );
        Some((size, window.scale_factor() * self.ui_scale.0.max(0.01)))
    }

    /// How large text and symbols are, against a screen 1080 pixels high.
    fn scale(&self, size: Vec2, pixels: f32) -> f32 {
        let hud = self.game.as_ref().map_or(1.0, |g| g.menu.hud_scale_value());
        text_scale(size.y / pixels, hud)
    }
}

/// On a small screen, such as that of a Steam Deck, text shrinks less than
/// the screen does, so that it can still be read.
fn text_scale(height: f32, hud_scale: f32) -> f32 {
    (height / 1080.0).clamp(0.9, 4.0) * hud_scale.clamp(0.75, 1.5)
}

#[derive(bevy::ecs::system::SystemParam)]
struct Fonts<'w> {
    font: Option<Res<'w, GameUiFont>>,
    bold: Option<Res<'w, GameUiFontBold>>,
}

impl Fonts<'_> {
    fn plain(&self) -> Option<&Handle<Font>> {
        self.font.as_ref()?.0.as_ref()
    }

    fn bold(&self) -> Option<&Handle<Font>> {
        let bold = self.bold.as_ref().and_then(|f| f.0.as_ref());
        bold.or_else(|| self.plain())
    }
}

// --- The marker -----------------------------------------------------------

#[derive(Component)]
struct Marker;

/// How far outside the target the marker's border begins, and how wide it is,
/// in the pixels of [`Val::Px`].
const MARKER_GAP: f32 = 1.0;
const MARKER_LINE: f32 = 2.0;

/// The marker's place in the pixels of [`Val::Px`]. It goes around what can be
/// seen of the target and stays on the screen. There is none for a target that
/// is out of view.
fn marker_at(target: Rect, clip: Option<Rect>, screen: Vec2, pixels: f32) -> Option<Rect> {
    let shown = Rect::from_corners(Vec2::ZERO, screen);
    let seen = clip.map_or(target, |clip| target.intersect(clip));
    if seen.intersect(shown).size().min_element() < 2.0 {
        return None;
    }
    let around = seen.inflate((MARKER_GAP + MARKER_LINE) * pixels);
    let at = around.intersect(shown);
    Some(Rect::from_corners(at.min / pixels, at.max / pixels))
}

/// Puts the marker around the target. Nothing changes, and so nothing is laid
/// out again, while the target stays where it is.
fn mark(
    mut commands: Commands,
    focus: Res<MenuFocus>,
    pointer: Res<MenuPointer>,
    targets: Res<MenuTargets>,
    screen: Screen,
    mut markers: Query<(&mut Node, &mut Visibility), With<Marker>>,
) {
    let at = (focus.is_shown() && pointer.free().is_none())
        .then(|| {
            let (size, pixels) = screen.size()?;
            let rect = focus.rect()?;
            let clip = targets.find(focus.target()?).and_then(|t| t.clip);
            marker_at(rect, clip, size, pixels)
        })
        .flatten();
    let Ok((mut node, mut seen)) = markers.single_mut() else {
        if let Some(at) = at {
            commands.spawn((
                Marker,
                marker_node(at),
                Visibility::Visible,
                BorderColor::all(HEADING),
                Outline::new(Val::Px(1.0), Val::ZERO, Color::BLACK.with_alpha(0.7)),
                GlobalZIndex(MARKER_LAYER),
            ));
        }
        return;
    };
    match at {
        Some(at) => {
            node.set_if_neq(marker_node(at));
            seen.set_if_neq(Visibility::Visible);
        }
        None => {
            seen.set_if_neq(Visibility::Hidden);
        }
    }
}

fn marker_node(at: Rect) -> Node {
    Node {
        position_type: PositionType::Absolute,
        left: Val::Px(at.min.x),
        top: Val::Px(at.min.y),
        width: Val::Px(at.width()),
        height: Val::Px(at.height()),
        border: UiRect::all(Val::Px(MARKER_LINE)),
        border_radius: ui_theme::radius(ui_theme::RADIUS_SM),
        ..default()
    }
}

// --- The hint bar ---------------------------------------------------------

/// Some buttons and what they do.
#[derive(Debug, Clone, PartialEq)]
struct Hint {
    symbols: Vec<Symbol>,
    label: Label,
}

/// What the hints go by.
struct Scene<'a> {
    /// The menus have the gamepad, and the player uses it.
    shown: bool,
    /// Combat took the gamepad from an open window, and the player uses the
    /// gamepad.
    waits: bool,
    /// This reads the gamepad with its own code, and the player uses the
    /// gamepad.
    reader: Option<Reader>,
    carrying: bool,
    free: bool,
    typing: bool,
    window: Option<&'a OpenWindow>,
    target: Option<&'a LiveTarget>,
    traits: Option<&'a WindowTraits>,
    /// The window has a list that goes on beyond what it shows.
    scrolls: bool,
    /// In [`WindowRingStyle::HoldAndRelease`], the button whose release ends
    /// the ring of windows, and whether the release opens a window.
    ring: Option<(P, bool)>,
    /// The ability wheel is in its edit mode.
    wheel: Option<Editing>,
    symbols: PadSymbols,
}

impl Scene<'_> {
    fn hints(&self) -> Vec<Hint> {
        let button = |role| self.symbols.of(role);
        let mut out = Vec::new();
        let mut say = |symbols: &[Symbol], label: Label| {
            out.push(Hint {
                symbols: symbols.to_vec(),
                label,
            });
        };
        if self.waits {
            say(&[button(Role::Start)], "Return to the window".into());
            return out;
        }
        if let Some(reader) = self.reader {
            // Swapped buttons are not swapped here.
            let [a, b, start] = [P::South, P::East, P::Start].map(Symbol::Button);
            match reader {
                Reader::Conversation { replies, lit } => {
                    if replies {
                        say(&[Symbol::LeftStick, Symbol::DPad(None)], "Choose".into());
                    }
                    if lit || !replies {
                        say(&[a], if replies { "Say it" } else { "Skip" }.into());
                    }
                    say(&[b], "Leave".into());
                }
                Reader::Binding { start_leaves: true } => say(&[start], "Cancel".into()),
                Reader::Binding { .. } | Reader::Screen => {}
            }
            return out;
        }
        if !self.shown {
            return out;
        }
        if self.window.is_some_and(|w| w.id == *RING_ID) {
            say(&[Symbol::DPad(None), Symbol::RightStick], "Choose".into());
            match self.ring {
                Some((held, true)) => say(&[Symbol::Button(held)], "Let go to open".into()),
                Some((held, false)) => say(&[Symbol::Button(held)], "Let go to close".into()),
                None => say(&[button(Role::Accept)], "Open".into()),
            }
            say(&[button(Role::Back)], "Close".into());
            return out;
        }
        match self.wheel {
            Some(Editing::Order { carries, turns }) => {
                let steps = [Symbol::DPad(None), Symbol::LeftStick, Symbol::RightStick];
                say(&steps, "Choose".into());
                let second = if carries { "Put down" } else { "Pick up" };
                say(&[button(Role::Second)], second.into());
                if turns {
                    let both = [button(Role::Tab(-1)), button(Role::Tab(1))];
                    say(&both, "Turn the wheel".into());
                }
                say(&[button(Role::Options)], "Change buttons".into());
                say(&[button(Role::Accept)], "Save".into());
                let leave = [button(Role::Back), button(Role::Start)];
                say(&leave, "Leave without saving".into());
                return out;
            }
            Some(Editing::Buttons) => {
                say(&[Symbol::LeftStick, Symbol::RightStick], "Choose".into());
                say(&[button(Role::Accept)], "Save buttons".into());
                say(&[button(Role::Back)], "Back without saving".into());
                say(&[button(Role::Start)], "Leave without saving".into());
                return out;
            }
            Some(Editing::Asks { free, hold }) => {
                let press = if free { "Use a press" } else { "Accept" };
                say(&[button(Role::Accept)], press.into());
                if hold {
                    say(&[button(Role::Second)], "Use a hold".into());
                }
                say(&[button(Role::Back)], "Cancel".into());
                return out;
            }
            None => {}
        }
        if self.carrying {
            say(&[Symbol::DPad(None)], "Move".into());
            say(&[button(Role::Accept)], "Put down".into());
            say(&[button(Role::Back)], "Cancel".into());
            return out;
        }
        if self.free {
            say(&[Symbol::RightStick], "Move the pointer".into());
            say(&[button(Role::Accept)], "Click".into());
            say(&[button(Role::Second)], "Right-click".into());
            say(&[button(Role::Back)], "Leave the pointer".into());
            return out;
        }

        let actions = self.target.map(|t| &t.actions);
        if let Some(axis) = actions.and_then(|a| a.adjust) {
            say(&[Symbol::DPad(Some(axis))], "Change".into());
        }
        match self.a_and_x() {
            (Some(a), Some(x)) if a == x => {
                say(&[button(Role::Accept), button(Role::Second)], a);
            }
            (a, x) => {
                if let Some(a) = a {
                    say(&[button(Role::Accept)], a);
                }
                if let Some(x) = x {
                    say(&[button(Role::Second)], x);
                }
            }
        }
        if let Some(actions) = actions {
            if let Some(options) = &actions.options {
                say(&[button(Role::Options)], options.clone());
            }
            if actions.drag && !actions.lifts() {
                let both = [button(Role::Accept), Symbol::DPad(None)];
                say(&both, "Hold to pick up".into());
            }
        }
        if let Some(label) = self.back() {
            say(&[button(Role::Back)], label.into());
        }
        let keyboard = self.window.is_some_and(|w| w.layer == Layer::Keyboard);
        if keyboard {
            say(&[button(Role::Start)], "Done".into());
        }
        // Preferences has its pages on the left on LB and RB, and its tabs at
        // the bottom on LT and RT.
        let (tabs, pages) = if self.window.is_some_and(|w| w.id == *ids::PREFERENCES) {
            ("Pages", "Tabs")
        } else {
            ("Tabs", "Pages")
        };
        if self.traits.is_some_and(|t| t.has_tabs) {
            let both = [button(Role::Tab(-1)), button(Role::Tab(1))];
            let label = if keyboard { "Move the cursor" } else { tabs };
            say(&both, label.into());
        }
        if self.traits.is_some_and(|t| t.has_pages) {
            let [left, right] = [button(Role::Page(-1)), button(Role::Page(1))];
            if keyboard {
                say(&[left], "Shift".into());
                say(&[right], "Other keys".into());
            } else {
                say(&[left, right], pages.into());
            }
        }
        if self.traits.is_some_and(|t| t.own_stick) {
            say(&[Symbol::RightStick], self.stick().into());
        } else if self.scrolls {
            say(&[Symbol::RightStick], "Scroll".into());
        }
        if self.wants_pointer() {
            say(&[button(Role::FreePointer)], "Free pointer".into());
        }
        out
    }

    /// What A and X do now.
    fn a_and_x(&self) -> (Option<Label>, Option<Label>) {
        let of_window = self.traits.and_then(|t| t.second.clone());
        let Some(actions) = self.target.map(|t| &t.actions) else {
            return (None, of_window);
        };
        let second = actions.second.clone();
        let a = if actions.lifts() {
            Some("Pick up".into())
        } else {
            // On a target that only takes the right click, A does that.
            actions.click.clone().or_else(|| second.clone())
        };
        (a, of_window.or(second))
    }

    /// What B does, in the order of `drive::back_step`.
    fn back(&self) -> Option<&'static str> {
        let window = self.window?;
        if self.typing && window.layer < Layer::Question {
            return Some("Stop typing");
        }
        if self.target.is_some_and(|t| t.marks.own_cancel) {
            return Some("Back");
        }
        if window.closer == Closer::Never {
            return None;
        }
        Some(match window.layer {
            Layer::Question => "Cancel",
            Layer::List | Layer::Keyboard => "Back",
            _ => "Close",
        })
    }

    fn stick(&self) -> &'static str {
        match self.window.map(|w| w.id.as_str()) {
            Some(ids::MAP) => "Move the map",
            Some(ids::GALAXY_MAP) => "Zoom the map",
            Some(ids::CHARACTER_SELECT) => "Turn the character",
            _ => "Turn the view",
        }
    }

    /// The focus reaches too little here, so the free pointer is worth a hint.
    fn wants_pointer(&self) -> bool {
        let map = self
            .window
            .is_some_and(|w| w.id == *ids::MAP || w.id == *ids::GALAXY_MAP);
        self.window.is_some() && (map || self.target.is_none())
    }
}

/// Where the bar can stand, the best place first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Spot {
    #[default]
    Bottom,
    BottomLeft,
    BottomRight,
    Top,
}

impl Spot {
    const ALL: [Spot; 4] = [Spot::Bottom, Spot::BottomLeft, Spot::BottomRight, Spot::Top];

    /// The bar's place. All lengths have the same unit.
    fn rect(self, bar: Vec2, screen: Vec2, gap: f32) -> Rect {
        let room = screen - bar;
        let min = match self {
            Spot::Bottom => Vec2::new(room.x * 0.5, room.y - gap),
            Spot::BottomLeft => Vec2::new(gap, room.y - gap),
            Spot::BottomRight => Vec2::new(room.x - gap, room.y - gap),
            Spot::Top => Vec2::new(room.x * 0.5, gap),
        };
        Rect::from_corners(min, min + bar)
    }

    /// The place that covers the least. The bar stays where it is unless
    /// another place is clearly better.
    fn best(now: Spot, bar: Vec2, screen: Vec2, gap: f32, buttons: &[Rect]) -> Spot {
        let covered = |spot: Spot| -> f32 {
            let at = spot.rect(bar, screen, gap);
            let area = |r: &Rect| {
                let both = r.intersect(at);
                both.width() * both.height()
            };
            buttons.iter().map(area).sum()
        };
        let mut best = Spot::Bottom;
        for spot in Spot::ALL {
            if covered(spot) < covered(best) {
                best = spot;
            }
        }
        let slack = bar.x * bar.y * 0.02;
        if covered(now) <= covered(best) + slack {
            now
        } else {
            best
        }
    }

    /// The row that holds the bar, as wide as the screen.
    fn node(self, gap: f32) -> Node {
        let (top, bottom) = match self {
            Spot::Top => (Val::Px(gap), Val::Auto),
            _ => (Val::Auto, Val::Px(gap)),
        };
        Node {
            position_type: PositionType::Absolute,
            left: Val::ZERO,
            width: Val::Percent(100.0),
            top,
            bottom,
            padding: UiRect::horizontal(Val::Px(gap)),
            justify_content: match self {
                Spot::Bottom | Spot::Top => JustifyContent::Center,
                Spot::BottomLeft => JustifyContent::FlexStart,
                Spot::BottomRight => JustifyContent::FlexEnd,
            },
            ..default()
        }
    }
}

/// The room between the bar and the edge of the screen, before scaling.
const BAR_GAP: f32 = 6.0;

/// The bar itself, inside its row.
#[derive(Component)]
struct HintBar;

/// What the bar shows now.
#[derive(Default)]
struct Bar {
    shown: Option<(Vec<Hint>, Family, f32)>,
    row: Option<Entity>,
    spot: Spot,
    /// The window and the tab it found its place for.
    found_for: Option<(WindowId, Option<Name>)>,
    /// Its size at the last layout, in physical pixels.
    size: Vec2,
}

/// Whether the player wants hints while this reads the gamepad.
fn has_hints(reader: &Reader, settings: &MenuFocusSettings) -> bool {
    settings.conversation_hints || !matches!(reader, Reader::Conversation { .. })
}

/// Everything the hints are read from.
#[derive(bevy::ecs::system::SystemParam)]
struct Known<'w> {
    focus: Res<'w, MenuFocus>,
    pointer: Res<'w, MenuPointer>,
    targets: Res<'w, MenuTargets>,
    windows: Res<'w, MenuWindows>,
    context: Res<'w, MenuContext>,
    settings: Res<'w, MenuFocusSettings>,
    symbols: Res<'w, PadSymbols>,
    ring: Res<'w, WindowRing>,
    wheel: Res<'w, WheelEdit>,
}

impl Known<'_> {
    fn scene(&self) -> Scene<'_> {
        let id = self.focus.window();
        let window = id.and_then(|id| self.windows.get(id.as_str()));
        let of_window = |t: &&LiveTarget| Some(&t.key.window) == id;
        let on_pad = self.focus.device() == MenuDevice::Pad;
        Scene {
            shown: self.focus.is_shown(),
            waits: self.focus.waits_for_start()
                && on_pad
                && self.context.other_reader.is_none()
                && self.windows.top().is_some_and(|w| !w.keeps_pad),
            reader: self
                .context
                .other_reader
                .filter(|reader| on_pad && has_hints(reader, &self.settings)),
            carrying: self.pointer.is_carrying(),
            free: self.pointer.free().is_some(),
            typing: self.context.typing,
            window,
            target: self.focus.target().and_then(|t| self.targets.find(t)),
            traits: id.and_then(|id| self.targets.traits(id)),
            scrolls: self
                .targets
                .lists
                .iter()
                .any(|l| Some(&l.window) == id && (l.before || l.after))
                || self
                    .targets
                    .live()
                    .iter()
                    .filter(of_window)
                    .any(|t| !t.is_shown()),
            ring: self
                .ring
                .waits_for()
                .filter(|_| self.settings.window_ring == WindowRingStyle::HoldAndRelease),
            wheel: self.wheel.now(),
            symbols: *self.symbols,
        }
    }

    /// The buttons that the bar should leave free, in physical pixels.
    fn buttons(&self) -> Vec<Rect> {
        let id = self.focus.window();
        let carrying = self.pointer.is_carrying();
        self.targets
            .live()
            .iter()
            .filter(|t| Some(&t.key.window) == id || carrying)
            .filter(|t| carrying || !t.marks.drop_only)
            .map(|t| t.clip.map_or(t.rect, |clip| t.rect.intersect(clip)))
            .collect()
    }
}

/// Shows what the buttons do.
fn show_bar(
    mut commands: Commands,
    known: Known,
    screen: Screen,
    fonts: Fonts,
    bars: Query<&ComputedNode, With<HintBar>>,
    mut rows: Query<&mut Node, Without<HintBar>>,
    mut bar: Local<Bar>,
) {
    let bar = &mut *bar;
    let hints = if known.settings.hint_bar {
        known.scene().hints()
    } else {
        Vec::new()
    };
    let size = screen.size().filter(|_| !hints.is_empty());
    let Some((size, pixels)) = size else {
        if let Some(row) = bar.row.take() {
            commands.entity(row).despawn();
        }
        (bar.shown, bar.found_for) = (None, None);
        return;
    };
    let scale = screen.scale(size, pixels);
    let gap = BAR_GAP * scale;

    if let Some(node) = bars.iter().next().filter(|n| n.size().x > 0.0) {
        bar.size = node.size();
    }
    let window = known.focus.window().cloned();
    let page = window
        .as_ref()
        .and_then(|w| known.targets.traits(w))
        .and_then(|t| t.page.clone());
    let place = window.map(|w| (w, page));
    let reader = known.context.other_reader;
    let spot = if matches!(reader, Some(Reader::Conversation { .. })) {
        bar.found_for = place;
        Spot::BottomLeft
    } else if place != bar.found_for {
        bar.found_for = place;
        Spot::Bottom
    } else {
        bar.spot
    };
    let spot = Spot::best(spot, bar.size, size, gap * pixels, &known.buttons());

    let now = (hints, known.symbols.family, scale);
    if bar.shown.as_ref() != Some(&now) {
        if let Some(row) = bar.row.take() {
            commands.entity(row).despawn();
        }
        let row = commands
            .spawn((spot.node(gap), GlobalZIndex(BAR_LAYER)))
            .with_children(|row| draw_bar(row, &now.0, now.1, scale, &fonts))
            .id();
        bar.row = Some(row);
        bar.shown = Some(now);
    } else if spot != bar.spot
        && let Some(mut node) = bar.row.and_then(|row| rows.get_mut(row).ok())
    {
        *node = spot.node(gap);
    }
    bar.spot = spot;
}

fn draw_bar(
    row: &mut ChildSpawnerCommands,
    hints: &[Hint],
    family: Family,
    scale: f32,
    fonts: &Fonts,
) {
    let px = |n: f32| Val::Px(n * scale);
    row.spawn((
        HintBar,
        Node {
            flex_wrap: FlexWrap::Wrap,
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            row_gap: px(3.0),
            // With the margin of a hint, it is 12 pixels at each end.
            padding: UiRect::axes(px(4.0), px(4.0)),
            border: UiRect::all(Val::Px(1.0)),
            border_radius: ui_theme::radius(ui_theme::RADIUS_MD * scale),
            ..default()
        },
        RetailPart::new(Part::ContentFrame, scale),
        BackgroundColor(ui_theme::PANEL_BG.with_alpha(0.90)),
        BorderColor::all(ui_theme::BORDER_PANEL),
    ))
    .with_children(|bar| {
        for hint in hints {
            bar.spawn(Node {
                margin: UiRect::horizontal(px(8.0)),
                align_items: AlignItems::Center,
                column_gap: px(4.0),
                ..default()
            })
            .with_children(|b| {
                for symbol in &hint.symbols {
                    symbols::draw(b, family, *symbol, 20.0 * scale, fonts.bold());
                }
                b.spawn((
                    Text::new(hint.label.clone()),
                    ui_theme::text_font(fonts.plain(), SIZE_BODY * scale),
                    TextColor(TEXT),
                    TextLayout::no_wrap(),
                ));
            });
        }
        bar.spawn(spare_pixel());
    });
}

/// One pixel more for the bar. Bevy adds the lengths of the hints once for the
/// bar's width and once more to see where a line has to break. The two sums
/// are rounded differently, so about one bar in six was a hair too narrow for
/// its own hints and got a second line. This node counts in the first sum only.
fn spare_pixel() -> Node {
    Node {
        width: Val::Px(1.0),
        min_width: Val::ZERO,
        max_width: Val::Px(1.0),
        flex_basis: Val::ZERO,
        flex_grow: 1.0,
        ..default()
    }
}

// --- The list of options --------------------------------------------------

/// One option, as the window it belongs to knows it.
#[derive(Debug, Clone, PartialEq)]
enum Choice {
    Sheet(sheet_ui::RowOption),
    Row(game_windows::RowOption),
}

type Choices = Vec<(Label, Choice)>;

/// How many frames the target may be missing before the list closes. A window
/// that redraws may need them.
const PATIENCE: u8 = 3;

/// The open list.
#[derive(Debug, Clone, PartialEq)]
struct Opened {
    target: TargetKey,
    /// The target's place when the list opened, in physical pixels.
    beside: Rect,
    /// The list and the further lists that its options opened, each with the
    /// row that was chosen last.
    levels: Vec<(Choices, usize)>,
    missing: u8,
}

impl Opened {
    fn new(target: TargetKey, beside: Rect, choices: Choices) -> Option<Self> {
        (!choices.is_empty()).then(|| Self {
            target,
            beside,
            levels: vec![(choices, 0)],
            missing: 0,
        })
    }

    fn rows(&self) -> &(Choices, usize) {
        // There is always one, because the list closes with the last.
        &self.levels[self.levels.len() - 1]
    }

    /// The option of a row. The focus comes back to it from a further list.
    fn choose(&mut self, row: usize) -> Option<Choice> {
        let (choices, chosen) = self.levels.last_mut()?;
        let choice = choices.get(row)?.1.clone();
        *chosen = row;
        Some(choice)
    }

    /// Takes what an option answered. Returns whether the list stays open.
    fn go_on(&mut self, further: Choices) -> bool {
        let stays = !further.is_empty();
        if stays {
            self.levels.push((further, 0));
        }
        stays
    }

    /// One list back. Returns whether one is left.
    fn back(&mut self) -> bool {
        self.levels.pop();
        !self.levels.is_empty()
    }

    /// Whether the list still fits its target. `now` is what the target offers
    /// now, or nothing if it is not on the screen.
    fn still_fits(&mut self, now: Option<Choices>) -> bool {
        match now {
            Some(now) => {
                self.missing = 0;
                self.levels.first().is_some_and(|(first, _)| *first == now)
            }
            None => {
                self.missing += 1;
                self.missing <= PATIENCE
            }
        }
    }
}

/// The list on the screen.
#[derive(Resource, Default)]
struct OptionList {
    open: Option<Opened>,
    /// What was drawn: the depth of the list and its scale.
    drawn: Option<(Entity, usize, f32)>,
}

/// A row of the list, by its number.
#[derive(Component)]
struct OptionRow(usize);

/// What the Abilities window and the vendor window need for their options.
#[derive(bevy::ecs::system::SystemParam)]
struct RowOptions<'w> {
    overlay: Option<ResMut<'w, Overlay>>,
    feed: Res<'w, Feed>,
    vendor: Res<'w, VendorSession>,
}

/// The options of a target now.
fn options_of(
    sources: &mut ParamSet<(sheet_ui::SheetOptions, RowOptions)>,
    target: &TargetKey,
) -> Choices {
    if game_windows::IDS.iter().any(|id| target.window == **id) {
        let rows = sources.p1();
        let found = game_windows::options_for(&target.id, &rows.vendor, &rows.feed.bar);
        return tagged(found, Choice::Row);
    }
    // It answers with nothing for the target of another window.
    tagged(sources.p0().of(target), Choice::Sheet)
}

/// Does what an option says, and returns the further list.
fn perform(
    sources: &mut ParamSet<(sheet_ui::SheetOptions, RowOptions)>,
    choice: Choice,
) -> Choices {
    match choice {
        Choice::Sheet(option) => tagged(sources.p0().choose(option), Choice::Sheet),
        Choice::Row(option) => {
            let mut rows = sources.p1();
            let RowOptions {
                overlay,
                feed,
                vendor,
            } = &mut rows;
            let Some(o) = overlay.as_deref_mut() else {
                return Vec::new();
            };
            let further = game_windows::perform(&option, vendor, &feed.bar, o);
            tagged(further, Choice::Row)
        }
    }
}

fn tagged<T>(options: Vec<(Label, T)>, tag: fn(T) -> Choice) -> Choices {
    options.into_iter().map(|(l, o)| (l, tag(o))).collect()
}

/// Opens, runs, draws and closes the list.
#[allow(clippy::too_many_arguments)]
fn options(
    mut commands: Commands,
    mut list: ResMut<OptionList>,
    mut sources: ParamSet<(sheet_ui::SheetOptions, RowOptions)>,
    mut presses: MessageReader<MenuPress>,
    clicked: Query<(&Interaction, &OptionRow), Changed<Interaction>>,
    focus: Res<MenuFocus>,
    closing: Res<Closing>,
    mut targets: ResMut<MenuTargets>,
    mut windows: ResMut<MenuWindows>,
    screen: Screen,
    fonts: Fonts,
) {
    let list = &mut *list;
    for press in presses.read() {
        match press.act {
            MenuAct::Options { own: false } => {
                let (Some(window), Some(id)) = (press.window.clone(), press.target.clone()) else {
                    continue;
                };
                let key = TargetKey { window, id };
                let Some(place) = targets.find(&key).map(seen_of) else {
                    continue;
                };
                let choices = options_of(&mut sources, &key);
                list.open = Opened::new(key, place, choices);
            }
            MenuAct::Close if press.is_for(OPTIONS_ID) => {
                // Start closes every window, and so every level of the list.
                let stays = list.open.as_mut().is_some_and(|open| open.back());
                if !stays || closing.all {
                    list.open = None;
                }
            }
            _ => {}
        }
    }

    // The mouse and a fight end it. The mouse has the right-click for what
    // the list offers.
    if !focus.is_shown() {
        list.open = None;
    }
    if let Some(open) = &mut list.open {
        let there = targets.find(&open.target).is_some();
        let now = there.then(|| options_of(&mut sources, &open.target));
        if !open.still_fits(now) {
            list.open = None;
        }
    }
    let row = clicked
        .iter()
        .find(|(state, _)| **state == Interaction::Pressed)
        .map(|(_, row)| row.0);
    if let Some(open) = &mut list.open
        && let Some(choice) = row.and_then(|row| open.choose(row))
    {
        let further = perform(&mut sources, choice);
        if !open.go_on(further) {
            list.open = None;
        }
    }

    let size = screen.size();
    let (Some(open), Some((size, pixels))) = (&list.open, size) else {
        if let Some((root, ..)) = list.drawn.take() {
            commands.entity(root).despawn();
            windows.close(OPTIONS_ID);
        }
        return;
    };
    let scale = screen.scale(size, pixels);
    let depth = open.levels.len();
    if let Some((_, was_deep, was)) = list.drawn
        && (was_deep, was) == (depth, scale)
    {
        return;
    }
    if let Some((root, ..)) = list.drawn.take() {
        commands.entity(root).despawn();
    }
    let (choices, chosen) = open.rows();
    let room = size / pixels;
    let shape = Shape::new(choices, scale, room);
    let beside = Rect::from_corners(open.beside.min / pixels, open.beside.max / pixels);
    let at = shape.beside(beside, room);
    let root = draw_list(&mut commands, choices, *chosen, depth, &shape, at, &fonts);
    list.drawn = Some((root, depth, scale));
    let place = Rect::from_corners(at * pixels, (at + shape.size) * pixels);
    let window = OpenWindow::new(OPTIONS_ID).layer(Layer::List);
    windows.open(window.rect(Some(place)));
    // Each level is a page of its own, so the focus starts afresh there.
    let traits = WindowTraits {
        page: Some(depth.to_string().into()),
        ..default()
    };
    targets.set_traits(OPTIONS_ID, traits);
}

/// What can be seen of a target, in physical pixels.
fn seen_of(target: &LiveTarget) -> Rect {
    let clip = target.clip.unwrap_or(target.rect);
    target.rect.intersect(clip)
}

/// The list's size and that of its rows, in the pixels of [`Val::Px`].
#[derive(Debug, Clone, Copy, PartialEq)]
struct Shape {
    size: Vec2,
    row: f32,
    text: f32,
    pad: f32,
}

impl Shape {
    const ROW: f32 = 30.0;
    const TEXT: f32 = SIZE_BODY;
    const PAD: f32 = 6.0;

    fn new(choices: &Choices, scale: f32, room: Vec2) -> Self {
        let rows = choices.len() as f32;
        // It shrinks where all its rows would not fit.
        let full = rows * Self::ROW + Self::PAD * 2.0;
        let scale = scale.min(room.y / full);
        let longest = choices.iter().map(|(l, _)| l.chars().count()).max();
        let letters = longest.unwrap_or(0) as f32;
        // A letter is a little more than half as wide as it is high.
        let wide = letters * Self::TEXT * 0.56 + Self::PAD * 6.0;
        let width = wide.clamp(150.0, 380.0) * scale;
        Self {
            size: Vec2::new(width.min(room.x), full * scale),
            row: Self::ROW * scale,
            text: Self::TEXT * scale,
            pad: Self::PAD * scale,
        }
    }

    /// The left top corner for a place beside the target: on its right, or on
    /// its left, or under or over a target that is too wide for both.
    fn beside(&self, target: Rect, room: Vec2) -> Vec2 {
        const GAP: f32 = 6.0;
        let most = (room - self.size).max(Vec2::ZERO);
        let (right, left) = (target.max.x + GAP, target.min.x - GAP - self.size.x);
        let (under, over) = (target.max.y + GAP, target.min.y - GAP - self.size.y);
        let at = if right <= most.x {
            Vec2::new(right, target.min.y)
        } else if left >= 0.0 {
            Vec2::new(left, target.min.y)
        } else if under <= most.y {
            Vec2::new(target.max.x - self.size.x, under)
        } else {
            Vec2::new(target.max.x - self.size.x, over)
        };
        at.clamp(Vec2::ZERO, most)
    }
}

/// The list looks like the open list of SWTOR's dropdown menus.
fn draw_list(
    commands: &mut Commands,
    choices: &Choices,
    chosen: usize,
    depth: usize,
    shape: &Shape,
    at: Vec2,
    fonts: &Fonts,
) -> Entity {
    let scale = shape.row / Shape::ROW;
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(at.x),
                top: Val::Px(at.y),
                width: Val::Px(shape.size.x),
                height: Val::Px(shape.size.y),
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::Center,
                padding: UiRect::horizontal(Val::Px(shape.pad)),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: ui_theme::radius(ui_theme::RADIUS_MD),
                ..default()
            },
            RetailPart::new(Part::DropdownList, scale),
            BackgroundColor(ui_theme::PANEL_BG),
            BorderColor::all(ui_theme::BORDER_ACCENT),
            FocusPolicy::Block,
            GlobalZIndex(LIST_LAYER),
        ))
        .with_children(|b| {
            for (n, (label, _)) in choices.iter().enumerate() {
                let id = TargetId::of("option", format_args!("{depth}-{n}"));
                let target = MenuTarget::new(OPTIONS_ID, id)
                    .in_list("options")
                    .click("Choose");
                b.spawn((
                    Button,
                    OptionRow(n),
                    if n == chosen { target.first() } else { target },
                    Node {
                        height: Val::Px(shape.row),
                        padding: UiRect::horizontal(Val::Px(shape.pad)),
                        align_items: AlignItems::Center,
                        // The art of a row ends a little under it.
                        overflow: Overflow::clip_x(),
                        ..default()
                    },
                    RetailPart::new(Part::DropdownRow, scale),
                    RetailControl::default(),
                ))
                .with_children(|row| {
                    row.spawn((
                        Text::new(label.clone()),
                        ui_theme::text_font(fonts.plain(), shape.text),
                        TextColor(TEXT),
                        TextLayout::no_wrap(),
                        RetailLabel,
                    ));
                });
            }
        })
        .id()
}

#[cfg(test)]
mod tests {
    use bevy::ui::UiGlobalTransform;

    use super::*;
    use crate::flash::window_frame::pad_tests::drawn;
    use crate::menu_focus::Actions;
    use crate::menu_focus::Axis;
    use crate::menu_focus::wheel_edit::WHEEL_EDIT_ID;

    fn live(target: MenuTarget) -> LiveTarget {
        LiveTarget {
            key: target.key,
            list: target.list,
            rect: Rect::new(10.0, 10.0, 50.0, 50.0),
            clip: None,
            actions: target.actions,
            marks: target.marks,
            aim: target.aim,
            entity: None,
            interacts: false,
        }
    }

    fn scene<'a>(window: &'a OpenWindow, target: Option<&'a LiveTarget>) -> Scene<'a> {
        Scene {
            shown: true,
            waits: false,
            reader: None,
            carrying: false,
            free: false,
            typing: false,
            window: Some(window),
            target,
            traits: None,
            scrolls: false,
            ring: None,
            wheel: None,
            symbols: PadSymbols::default(),
        }
    }

    /// The hints as text, with the buttons named by their place.
    fn texts(scene: &Scene) -> Vec<String> {
        let symbol = |s: &Symbol| match s {
            Symbol::Button(b) => symbols::name(Family::Xbox, *b).to_string(),
            Symbol::DPad(_) => "D-pad".to_string(),
            Symbol::LeftStick => "Left stick".to_string(),
            Symbol::RightStick => "Stick".to_string(),
        };
        let text = |h: Hint| {
            let symbols: Vec<String> = h.symbols.iter().map(symbol).collect();
            format!("{} {}", symbols.join("+"), h.label)
        };
        scene.hints().into_iter().map(text).collect()
    }

    #[test]
    fn an_item_at_a_vendor_shows_what_its_buttons_do() {
        let bag = OpenWindow::new("bag");
        let item = MenuTarget::new("bag", "slot").no_click();
        let item = live(item.second("Sell").options("Options").drag());
        assert_eq!(
            texts(&scene(&bag, Some(&item))),
            ["A Pick up", "X Sell", "Y Options", "B Close"]
        );
        // An ability also has a click, so A has to be held to pick it up.
        let ability = MenuTarget::new("bag", "ability").click("Use").drag();
        assert_eq!(
            texts(&scene(&bag, Some(&live(ability)))),
            ["A Use", "A+D-pad Hold to pick up", "B Close"]
        );
        // Without the drag, A does what X does.
        let item = live(MenuTarget::new("bag", "slot").no_click().second("Repair"));
        assert_eq!(texts(&scene(&bag, Some(&item))), ["A+X Repair", "B Close"]);
    }

    #[test]
    fn x_can_belong_to_the_whole_window() {
        let window = OpenWindow::new(ids::LOOT);
        let item = MenuTarget::new(ids::LOOT, "item").no_click().second("Take");
        let item = live(item);
        let traits = WindowTraits {
            second: Some("Take all".into()),
            ..default()
        };
        let mut scene = scene(&window, Some(&item));
        assert_eq!(texts(&scene), ["A+X Take", "B Close"]);
        scene.traits = Some(&traits);
        assert_eq!(texts(&scene), ["A Take", "X Take all", "B Close"]);
        let button = live(MenuTarget::new(ids::LOOT, "all").click("Take all"));
        scene.target = Some(&button);
        assert_eq!(texts(&scene), ["A+X Take all", "B Close"]);
        // X works before the focus is on anything.
        scene.target = None;
        assert_eq!(texts(&scene)[0], "X Take all");
    }

    #[test]
    fn a_window_shows_its_tabs_pages_and_stick() {
        let window = OpenWindow::new("prefs");
        let volume = live(MenuTarget::new("prefs", "volume").adjust(Axis::Across));
        let traits = WindowTraits {
            has_tabs: true,
            has_pages: true,
            ..default()
        };
        let mut scene = scene(&window, Some(&volume));
        scene.traits = Some(&traits);
        scene.scrolls = true;
        assert_eq!(
            texts(&scene),
            [
                "D-pad Change",
                "B Close",
                "LB+RB Tabs",
                "LT+RT Pages",
                "Stick Scroll"
            ]
        );
        let own = WindowTraits {
            own_stick: true,
            ..default()
        };
        scene.traits = Some(&own);
        assert_eq!(texts(&scene)[2..], ["Stick Turn the view"]);
    }

    #[test]
    fn preferences_and_the_keyboard_have_their_own_words_for_the_shoulders() {
        let window = OpenWindow::new(ids::PREFERENCES);
        let traits = WindowTraits {
            has_tabs: true,
            has_pages: true,
            ..default()
        };
        let mut preferences = scene(&window, None);
        preferences.traits = Some(&traits);
        assert_eq!(texts(&preferences)[1..3], ["LB+RB Pages", "LT+RT Tabs"]);

        let window = OpenWindow::new("keyboard").layer(Layer::Keyboard);
        let mut keyboard = scene(&window, None);
        keyboard.traits = Some(&traits);
        assert_eq!(
            texts(&keyboard)[1..5],
            [
                "Menu Done",
                "LB+RB Move the cursor",
                "LT Shift",
                "RT Other keys"
            ]
        );
    }

    #[test]
    fn swapped_buttons_show_swapped() {
        let window = OpenWindow::new("menu");
        let entry = live(MenuTarget::new("menu", "save").click("Open"));
        let mut scene = scene(&window, Some(&entry));
        scene.symbols.swap = true;
        let hints = scene.hints();
        assert_eq!(hints[0].symbols, [Symbol::Button(P::East)]);
        assert_eq!(hints[1].symbols, [Symbol::Button(P::South)]);
    }

    #[test]
    fn b_is_named_after_what_it_does() {
        let back = |window: &OpenWindow, target: Option<&LiveTarget>, typing| {
            let mut scene = scene(window, target);
            scene.typing = typing;
            scene.back()
        };
        let window = OpenWindow::new("window");
        assert_eq!(back(&window, None, false), Some("Close"));
        assert_eq!(back(&window, None, true), Some("Stop typing"));
        let own = live(MenuTarget::new("window", "row").own_cancel());
        assert_eq!(back(&window, Some(&own), false), Some("Back"));
        let question = OpenWindow::question("question");
        assert_eq!(back(&question, None, true), Some("Cancel"));
        let list = OpenWindow::new("list").layer(Layer::List);
        assert_eq!(back(&list, None, false), Some("Back"));
        let defeat = OpenWindow::new("defeat").closer(Closer::Never);
        assert_eq!(back(&defeat, None, false), None);
    }

    #[test]
    fn carrying_combat_and_the_free_pointer_have_their_own_hints() {
        let window = OpenWindow::new("bag");
        let item = live(MenuTarget::new("bag", "slot").second("Use").drag());
        let mut scene = scene(&window, Some(&item));
        scene.carrying = true;
        assert_eq!(texts(&scene), ["D-pad Move", "A Put down", "B Cancel"]);
        (scene.carrying, scene.free) = (false, true);
        assert_eq!(texts(&scene)[1..3], ["A Click", "X Right-click"]);
        scene.free = false;
        scene.shown = false;
        assert!(texts(&scene).is_empty());
        scene.waits = true;
        assert_eq!(texts(&scene), ["Menu Return to the window"]);
    }

    #[test]
    fn a_conversation_and_a_new_binding_have_their_own_hints() {
        let window = OpenWindow::new("prefs");
        let mut scene = scene(&window, None);
        // The focus is not shown while something else reads the gamepad.
        scene.shown = false;
        let mut of = |reader| {
            scene.reader = Some(reader);
            texts(&scene)
        };
        let mut talk = |replies, lit| of(Reader::Conversation { replies, lit });
        let choose = "Left stick+D-pad Choose";
        assert_eq!(talk(true, true), [choose, "A Say it", "B Leave"]);
        // A does nothing yet.
        assert_eq!(talk(true, false), [choose, "B Leave"]);
        assert_eq!(talk(false, false), ["A Skip", "B Leave"]);
        let start_leaves = true;
        assert_eq!(of(Reader::Binding { start_leaves }), ["Menu Cancel"]);
        let start_leaves = false;
        assert!(of(Reader::Binding { start_leaves }).is_empty());
        assert!(of(Reader::Screen).is_empty());

        // The menus swap A and B, but a conversation does not.
        scene.symbols.swap = true;
        let (replies, lit) = (false, false);
        scene.reader = Some(Reader::Conversation { replies, lit });
        assert_eq!(texts(&scene), ["A Skip", "B Leave"]);
    }

    #[test]
    fn the_hints_in_conversations_have_their_own_switch() {
        let (replies, lit) = (true, false);
        let conversation = Reader::Conversation { replies, lit };
        let binding = Reader::Binding { start_leaves: true };
        let mut settings = MenuFocusSettings::default();
        assert!(has_hints(&conversation, &settings) && has_hints(&binding, &settings));
        settings.conversation_hints = false;
        assert!(!has_hints(&conversation, &settings) && has_hints(&binding, &settings));
    }

    #[test]
    fn the_ring_and_the_maps_have_their_own_hints() {
        let ring = OpenWindow::new(RING_ID);
        assert_eq!(
            texts(&scene(&ring, None)),
            ["D-pad+Stick Choose", "A Open", "B Close"]
        );
        for (lit, end) in [(true, "Let go to open"), (false, "Let go to close")] {
            let held = Scene {
                ring: Some((P::Start, lit)),
                ..scene(&ring, None)
            };
            let end = format!("Menu {end}");
            assert_eq!(texts(&held), ["D-pad+Stick Choose", &end, "B Close"]);
        }
        let map = OpenWindow::new(ids::GALAXY_MAP);
        assert!(texts(&scene(&map, None)).contains(&"RS Free pointer".to_string()));
        let (edit, turns) = (OpenWindow::new(WHEEL_EDIT_ID), true);
        let shown = |editing| {
            texts(&Scene {
                wheel: Some(editing),
                ..scene(&edit, None)
            })
        };
        for (carries, x) in [(false, "X Pick up"), (true, "X Put down")] {
            let all = [
                "D-pad+Left stick+Stick Choose",
                x,
                "LB+RB Turn the wheel",
                "Y Change buttons",
                "A Save",
                "B+Menu Leave without saving",
            ];
            assert_eq!(shown(Editing::Order { carries, turns }), all);
        }
        let buttons = [
            "Left stick+Stick Choose",
            "A Save buttons",
            "B Back without saving",
            "Menu Leave without saving",
        ];
        assert_eq!(shown(Editing::Buttons), buttons);
        for (free, accept) in [(false, "A Accept"), (true, "A Use a press")] {
            let asks = [accept, "X Use a hold", "B Cancel"];
            assert_eq!(shown(Editing::Asks { free, hold: true }), asks);
            let asks = [accept, "B Cancel"];
            assert_eq!(shown(Editing::Asks { free, hold: false }), asks);
        }
    }

    #[test]
    fn the_marker_goes_around_what_is_seen_of_the_target() {
        let screen = Vec2::new(1280.0, 800.0);
        let target = Rect::new(100.0, 100.0, 200.0, 140.0);
        let grown = MARKER_GAP + MARKER_LINE;
        assert_eq!(
            marker_at(target, None, screen, 1.0),
            Some(target.inflate(grown))
        );
        // Two physical pixels for each one of the layout.
        let half = marker_at(target, None, screen, 2.0).unwrap();
        assert_eq!(half.min, Vec2::splat(50.0 - grown));
        let clip = Rect::new(0.0, 120.0, 400.0, 400.0);
        let cut = marker_at(target, Some(clip), screen, 1.0).unwrap();
        assert_eq!(cut.min.y, 120.0 - grown);
        let gone = Rect::new(0.0, 300.0, 400.0, 400.0);
        assert_eq!(marker_at(target, Some(gone), screen, 1.0), None);
        // At the edge of a small window it stays inside.
        let corner = Rect::new(0.0, 0.0, 1280.0, 800.0);
        assert_eq!(marker_at(corner, None, screen, 1.0), Some(corner));
    }

    #[test]
    fn the_bar_leaves_the_windows_buttons_free() {
        let screen = Vec2::new(1280.0, 800.0);
        let bar = Vec2::new(500.0, 32.0);
        let best = |now, buttons: &[Rect]| Spot::best(now, bar, screen, 6.0, buttons);
        assert_eq!(best(Spot::Bottom, &[]), Spot::Bottom);
        let middle = Rect::new(560.0, 760.0, 720.0, 790.0);
        assert_eq!(best(Spot::Bottom, &[middle]), Spot::BottomLeft);
        let left = Rect::new(20.0, 760.0, 200.0, 790.0);
        assert_eq!(best(Spot::Bottom, &[middle, left]), Spot::BottomRight);
        let right = Rect::new(1100.0, 760.0, 1270.0, 790.0);
        assert_eq!(best(Spot::Bottom, &[middle, left, right]), Spot::Top);
        // It does not jump back while its place is free.
        assert_eq!(best(Spot::BottomLeft, &[]), Spot::BottomLeft);
        // Every place is on the screen.
        for spot in Spot::ALL {
            let at = spot.rect(bar, screen, 6.0);
            assert!(at.min.min_element() >= 0.0);
            assert!(at.max.x <= screen.x && at.max.y <= screen.y);
        }
    }

    /// The places of the hints and of the bar around them, for each bar.
    fn laid_out(screen: UVec2, bars: &[(Vec<Hint>, Family, f32)]) -> Vec<(Rect, Vec<Rect>)> {
        let fonts = Fonts {
            font: None,
            bold: None,
        };
        let mut rows = Vec::new();
        let mut app = drawn(screen, |commands| {
            for (hints, family, scale) in bars {
                let row = commands
                    .spawn(Spot::Bottom.node(BAR_GAP * scale))
                    .with_children(|row| draw_bar(row, hints, *family, *scale, &fonts))
                    .id();
                rows.push(row);
            }
        });
        let world = app.world_mut();
        let mut nodes = world.query::<(&ComputedNode, &UiGlobalTransform)>();
        let mut children = world.query::<&Children>();
        let place = |world: &World, nodes: &QueryState<_>, id| {
            let (node, at): (&ComputedNode, &UiGlobalTransform) =
                nodes.get_manual(world, id).unwrap();
            Rect::from_center_size(at.translation, node.size())
        };
        nodes.update_archetypes(world);
        children.update_archetypes(world);
        rows.iter()
            .map(|row| {
                let bar = children.get_manual(world, *row).unwrap()[0];
                let hints = children.get_manual(world, bar).unwrap().iter();
                let mut hints: Vec<Rect> = hints.map(|h| place(world, &nodes, h)).collect();
                hints.pop();
                (place(world, &nodes, bar), hints)
            })
            .collect()
    }

    /// Many bars of different lengths, for every family of symbols.
    fn many_bars() -> Vec<(Vec<Hint>, Family, f32)> {
        let hint = |symbols: &[Symbol], label: &'static str| Hint {
            symbols: symbols.to_vec(),
            label: label.into(),
        };
        let button = Symbol::Button;
        let tabs = hint(&[button(P::LeftBumper), button(P::RightBumper)], "Tabs");
        let pages = hint(&[button(P::LeftTrigger), button(P::RightTrigger)], "Pages");
        let sets = [
            vec![
                hint(&[button(P::South)], "Open"),
                hint(&[button(P::East)], "Close"),
            ],
            vec![
                hint(&[button(P::West)], "Buy"),
                hint(&[button(P::North)], "Options"),
                hint(&[button(P::East)], "Close"),
                tabs.clone(),
                pages.clone(),
            ],
            vec![
                hint(&[button(P::West)], "Equip"),
                hint(&[button(P::North)], "Options"),
                hint(&[button(P::South), Symbol::DPad(None)], "Hold to pick up"),
                hint(&[button(P::East)], "Close"),
                tabs,
                pages,
                hint(&[Symbol::RightStick], "Turn the view"),
            ],
        ];
        let mut out = Vec::new();
        for hints in sets {
            for family in Family::ALL {
                for step in 0..31 {
                    out.push((hints.clone(), family, 0.9 + 0.02 * step as f32));
                }
            }
        }
        out
    }

    /// The hints of each line. A new line begins further left.
    fn lines(hints: Vec<Rect>) -> Vec<Vec<Rect>> {
        let mut out: Vec<Vec<Rect>> = Vec::new();
        for hint in hints {
            match out.last_mut() {
                Some(line) if line[line.len() - 1].max.x < hint.min.x => line.push(hint),
                _ => out.push(vec![hint]),
            }
        }
        out
    }

    #[test]
    fn a_bar_that_fits_the_screen_stays_on_one_line() {
        let bars = many_bars();
        let places = laid_out(UVec2::new(1920, 1080), &bars);
        let mut broken = Vec::new();
        for ((_, family, scale), (bar, hints)) in bars.iter().zip(places) {
            assert!(bar.width() > 100.0 && bar.width() < 1800.0, "{bar:?}");
            if lines(hints).len() > 1 {
                broken.push((family, scale, bar.width()));
            }
        }
        let (count, all) = (broken.len(), bars.len());
        assert!(count == 0, "{count} of {all} break: {broken:?}");
    }

    #[test]
    fn a_bar_that_is_too_long_breaks_and_stays_on_the_screen() {
        let bars = many_bars();
        let mut broke = 0;
        for (bar, hints) in laid_out(UVec2::new(480, 800), &bars) {
            assert!(bar.min.x >= 0.0 && bar.max.x <= 480.0, "{bar:?}");
            let lines = lines(hints);
            broke += usize::from(lines.len() > 1);
            for line in lines {
                let (first, last) = (line[0], line[line.len() - 1]);
                assert!(bar.contains(first.min) && bar.contains(last.max));
                let middle = (first.min.x + last.max.x) * 0.5;
                assert!(
                    (middle - bar.center().x).abs() <= 1.5,
                    "{line:?} in {bar:?}"
                );
            }
        }
        assert!(broke > bars.len() / 4, "only {broke} break");
    }

    fn key() -> TargetKey {
        TargetKey {
            window: "openhero_abilities".into(),
            id: "abilities/7".into(),
        }
    }

    fn choices(options: &[(&'static str, game_windows::RowOption)]) -> Choices {
        let choice = |(label, option): &(&'static str, game_windows::RowOption)| {
            ((*label).into(), Choice::Row(option.clone()))
        };
        options.iter().map(choice).collect()
    }

    fn ability() -> Choices {
        use game_windows::RowOption as O;
        choices(&[("Use", O::Use(7)), ("Put on quickbar", O::PutOnQuickbar(7))])
    }

    #[test]
    fn an_option_can_open_a_further_list_and_b_goes_back() {
        use game_windows::RowOption as O;
        assert_eq!(Opened::new(key(), Rect::default(), Vec::new()), None);
        let mut open = Opened::new(key(), Rect::default(), ability()).unwrap();
        assert_eq!(open.choose(9), None);
        assert_eq!(open.choose(1), Some(Choice::Row(O::PutOnQuickbar(7))));
        let slot = O::QuickbarSlot {
            ability: 7,
            slot: 1,
        };
        assert!(open.go_on(choices(&[("Slot 1", slot.clone())])));
        assert_eq!(open.rows().0.len(), 1);
        assert_eq!(open.choose(0), Some(Choice::Row(slot)));
        assert!(!open.go_on(Vec::new()), "it is done");

        assert!(open.back());
        assert_eq!(open.rows(), &(ability(), 1), "back on the same row");
        assert!(!open.back());
    }

    #[test]
    fn the_list_goes_when_its_target_does() {
        let mut open = Opened::new(key(), Rect::default(), ability()).unwrap();
        for _ in 0..PATIENCE {
            assert!(open.still_fits(None));
        }
        assert!(open.still_fits(Some(ability())), "it was only redrawn");
        for _ in 0..PATIENCE {
            assert!(open.still_fits(None));
        }
        assert!(!open.still_fits(None));
        // Something else is in the same slot now.
        assert!(!open.still_fits(Some(Vec::new())));
    }

    #[test]
    fn the_list_stands_beside_its_target_on_every_screen() {
        let twelve: Choices = (0..12)
            .map(|n| {
                let option = game_windows::RowOption::Use(n);
                (format!("Slot {n}, Overload").into(), Choice::Row(option))
            })
            .collect();
        for room in [
            Vec2::new(640.0, 480.0),
            Vec2::new(1280.0, 800.0),
            Vec2::new(3840.0, 2160.0),
        ] {
            let shape = Shape::new(&twelve, text_scale(room.y, 1.5), room);
            let shown = Rect::from_corners(Vec2::ZERO, room);
            for at in [0.0, 0.25, 0.5, 0.95] {
                let slot = Rect::from_center_size(room * at, Vec2::splat(40.0));
                let min = shape.beside(slot, room);
                let list = Rect::from_corners(min, min + shape.size);
                assert!(shown.inflate(0.01).contains(list.min), "{room} {at}");
                assert!(shown.inflate(0.01).contains(list.max), "{room} {at}");
                assert!(list.intersect(slot).is_empty(), "{room} {at}");
            }
            // A row as wide as the screen leaves room only under it.
            let wide = Rect::new(0.0, 0.0, room.x, 30.0);
            let min = shape.beside(wide, room);
            assert!(min.y >= 0.0 && min.y + shape.size.y <= room.y + 0.01);
        }
    }

    #[test]
    fn a_target_without_labels_has_no_hints_of_its_own() {
        let window = OpenWindow::new("window");
        let mut row = live(MenuTarget::new("window", "row"));
        row.actions = Actions::default();
        assert_eq!(texts(&scene(&window, Some(&row))), ["B Close"]);
    }
}
