//! The tactical style's pause banner and its strip of lined-up actions.
//!
//! The arrangement is KOTOR's: the next action stands in a large box, the
//! ones after it wait in a bar that points into it, nearest first, and
//! CANCEL COMBAT is underneath. The look is SWTOR's: quickbar slots in a
//! steel tray and a notice in gold that fades at its sides, drawn with
//! OpenHero's shared theme (`ui_theme`, `docs/DOCKED-BEVY-PANELS.md`) and the
//! abilities' icons from the player's install.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use bevy::prelude::*;
use bevy::text::LetterSpacing;
use bevy::window::PrimaryWindow;
use input::options::CombatStyle;
use play::queue::Press;
use play::tactical::CAPACITY;

use super::kit::{Middle, Paint, Parent, Right};
use super::{GameUiFont, Overlay, ui_theme};

/// Every position, in design units: one is a pixel on a 1920 by 1080 screen.
pub(super) mod layout {
    use super::CAPACITY;

    pub const SCREEN: (f32, f32) = (1920.0, 1080.0);
    /// How far the strip's lower edge is from the screen's: just over the
    /// experience bar, or over the first quickbar when that is up.
    pub const FROM_BOTTOM: f32 = 34.0;
    pub const OVER_BARS: f32 = 290.0;
    pub const BANNER_TOP: f32 = 130.0;
    pub const BANNER: (f32, f32) = (640.0, 78.0);

    pub const CELL: f32 = 52.0;
    pub const GAP: f32 = 6.0;
    pub const PAD: f32 = 8.0;
    pub const NEXT: f32 = 92.0;
    pub const NEXT_ICON: f32 = 72.0;
    pub const POINT: f32 = 26.0;
    pub const BUTTON: f32 = 34.0;

    pub const BAR_W: f32 =
        PAD * 2.0 + (CAPACITY - 1) as f32 * CELL + (CAPACITY - 2) as f32 * GAP + POINT;
    pub const BAR_H: f32 = CELL + PAD * 2.0;
    pub const WIDTH: f32 = BAR_W + NEXT;
    pub const HEIGHT: f32 = NEXT + GAP + BUTTON;

    /// Where the place `n` of the line is drawn: its left, top and size.
    pub fn cell(n: usize) -> (f32, f32, f32) {
        if n == 0 {
            let inset = (NEXT - NEXT_ICON) * 0.5;
            return (BAR_W + inset, inset, NEXT_ICON);
        }
        // The second action is the one nearest the large box. The bar stands
        // on the box's lower edge, which leaves room for a name over it.
        let x = BAR_W - POINT - PAD - n as f32 * CELL - (n - 1) as f32 * GAP;
        (x, NEXT - PAD - CELL, CELL)
    }

    pub fn scale(width: f32, height: f32) -> f32 {
        (width / SCREEN.0).min(height / SCREEN.1)
    }
}

/// How long an action must wait before the strip shows it.
const SETTLE: Duration = Duration::from_millis(80);

#[derive(Component)]
pub(super) struct Root;

/// What a click does.
#[derive(Component, Clone, Copy, PartialEq, Debug)]
pub(super) enum Click {
    /// Takes one action out of the line.
    Remove(usize),
    CancelCombat,
}

/// One lined-up action as the strip shows it.
#[derive(Debug, Clone, PartialEq)]
struct Cell {
    /// Shown when there is no picture.
    name: String,
    icon: Option<Handle<Image>>,
}

/// Everything one drawing shows; it is drawn again only when this changes.
#[derive(Debug, Clone, PartialEq)]
struct View {
    screen: Vec2,
    /// The quickbars are away, so it stands in their place.
    low: bool,
    paused: bool,
    /// The key that goes on with the fight.
    resume: String,
    cells: Vec<Cell>,
    /// The basic attack that goes on while nothing is lined up.
    auto: Option<Cell>,
}

#[derive(Default)]
pub(super) struct Drawn {
    view: Option<View>,
    waiting_since: Option<Instant>,
    icons: Icons,
}

/// The icons read so far, by name; `None` where the install has none.
#[derive(Default)]
pub(super) struct Icons(HashMap<String, Option<Handle<Image>>>);

impl Icons {
    pub(super) fn get(
        &mut self,
        icon: &str,
        install: Option<&viewer::SharedInstall>,
        images: &mut Assets<Image>,
    ) -> Option<Handle<Image>> {
        let install = install.filter(|_| !icon.is_empty())?;
        if let Some(known) = self.0.get(icon) {
            return known.clone();
        }
        let read = super::wardrobe_ui::load_icon(&install.0, icon).map(|i| images.add(i));
        self.0.insert(icon.to_string(), read.clone());
        read
    }
}

type Clicked = (Changed<Interaction>, With<Click>);

/// Answers clicks on the strip, then draws it if what it shows has changed.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(super) fn update(
    mut commands: Commands,
    mut game: ResMut<crate::Game>,
    mut overlay: Option<ResMut<Overlay>>,
    (windows, ui_scale): (Query<&Window, With<PrimaryWindow>>, Res<UiScale>),
    inventory: Res<super::inventory_ui::PlayerInventory>,
    install: Option<Res<viewer::SharedInstall>>,
    mut images: ResMut<Assets<Image>>,
    fonts: (Res<GameUiFont>, Res<super::render::GameUiFontBold>),
    mut buttons: Query<(&Interaction, &Click, &mut BorderColor), Clicked>,
    roots: Query<Entity, With<Root>>,
    loading: Query<(), With<crate::LoadingScreen>>,
    mut drawn: Local<Drawn>,
) {
    let g = &mut *game;
    for (interaction, click, mut border) in &mut buttons {
        *border = BorderColor::all(border_of(*click, *interaction != Interaction::None));
        if *interaction == Interaction::Pressed {
            match *click {
                Click::Remove(n) => {
                    g.tactical.orders.remove(n);
                }
                Click::CancelCombat => viewer_combat::tactical::cancel_all(g),
            }
        }
    }
    // An action used at once is in the line for a single frame, which would
    // only flicker.
    let waiting = !g.tactical.orders.is_empty();
    let since = drawn.waiting_since.filter(|_| waiting);
    drawn.waiting_since = since.or_else(|| waiting.then(Instant::now));
    let settled = g.tactical.paused || since.is_some_and(|t| t.elapsed() > SETTLE);
    let fighting =
        g.tactical.auto.is_some() || g.world.unit(sim::demo::PLAYER).is_some_and(|u| u.in_combat);
    let shows = (g.tactical.paused || fighting || (waiting && settled))
        && may_show(g, overlay.as_deref(), &loading);
    let view = windows.single().ok().filter(|_| shows).map(|w| View {
        screen: Vec2::new(w.width(), w.height()) / ui_scale.0.max(0.01),
        low: is_low(overlay.as_deref()),
        paused: g.tactical.paused,
        resume: resume_key(g),
        cells: g
            .tactical
            .orders
            .iter()
            .filter(|_| settled)
            .map(|o| match o.press {
                Press::Rotation => Cell {
                    name: "Rotation".into(),
                    icon: None,
                },
                Press::Ability(a) => {
                    let text = crate::armory::effect_text(a);
                    Cell {
                        name: text.name.to_string(),
                        icon: drawn.icons.get(&text.icon, install.as_deref(), &mut images),
                    }
                }
                Press::Item(id) => {
                    let id = inventory.stack_like(id);
                    let item = inventory.bag.iter().flatten().find(|i| Some(i.id) == id);
                    let icon = item.map_or("", |i| &i.icon);
                    Cell {
                        name: item.map_or_else(|| "Item".into(), |i| i.name.clone()),
                        icon: drawn.icons.get(icon, install.as_deref(), &mut images),
                    }
                }
            })
            .collect(),
        auto: g.tactical.auto.map(|_| {
            let text = crate::armory::effect_text(g.basic);
            Cell {
                name: text.name.to_string(),
                icon: drawn.icons.get(&text.icon, install.as_deref(), &mut images),
            }
        }),
    });
    if view == drawn.view {
        return;
    }
    for root in &roots {
        commands.entity(root).despawn();
    }
    if let Some(o) = overlay.as_deref_mut() {
        o.tactical_strip = view.as_ref().map(|v| strip_rect(v.screen, v.low));
    }
    if let Some(v) = &view {
        draw(&mut commands, v, fonts.0.0.clone(), fonts.1.0.clone());
    }
    drawn.view = view;
}

/// Whether the tactical style's interface may be up at all: not over a window
/// that takes over, a loading screen or a conversation.
pub(super) fn may_show(
    g: &crate::Game,
    overlay: Option<&Overlay>,
    loading: &Query<(), With<crate::LoadingScreen>>,
) -> bool {
    g.style == CombatStyle::Tactical
        && !overlay.is_some_and(|o| !o.shown || o.modal_open())
        && loading.is_empty()
        && !crate::charselect::active()
        && !crate::ccs::active()
        && !g.menu.open
        && !g.flash_prefs_open
        && !g.creating
        && g.defeat.is_none()
        && g.talk.is_none()
}

/// Whether the first quickbar is away, which leaves its place to the strip.
pub(super) fn is_low(overlay: Option<&Overlay>) -> bool {
    overlay.is_none_or(|o| o.tactical_layout.bars_away())
}

/// The strip's place as shares of the screen: left, top, right, bottom.
pub(super) fn strip_rect(screen: Vec2, low: bool) -> [f32; 4] {
    let s = layout::scale(screen.x, screen.y);
    let (w, h) = (layout::WIDTH * s, layout::HEIGHT * s);
    let left = (screen.x - w) * 0.5;
    let under = if low {
        layout::FROM_BOTTOM
    } else {
        layout::OVER_BARS
    };
    let top = screen.y - under * s - h;
    [
        left / screen.x,
        top / screen.y,
        (left + w) / screen.x,
        (top + h) / screen.y,
    ]
}

/// Whether the mouse, in shares of the screen, is over the strip, the
/// ability selector or the cards in the corner.
pub(super) fn covers(o: &Overlay, x: f32, y: f32) -> bool {
    [o.tactical_strip, o.tactical_picker, o.tactical_corner]
        .into_iter()
        .flatten()
        .any(|[l, t, r, b]| (l..=r).contains(&x) && (t..=b).contains(&y))
}

/// The key or button that ends the pause, for the device last used.
fn resume_key(g: &crate::Game) -> String {
    let pad = g.frame.last_device == input::Device::Gamepad;
    let at = if pad {
        input::options::PAD
    } else {
        input::options::KEYBOARD
    };
    g.mapper
        .profiles
        .get(at)
        .and_then(|p| {
            p.binds
                .iter()
                .filter(|(_, a)| **a == input::Action::TacticalPause)
                .map(|(b, _)| input::options::source_name(&b.source))
                .min()
        })
        .unwrap_or_default()
}

fn border_of(click: Click, hovered: bool) -> Color {
    match (click, hovered) {
        (_, true) => ui_theme::BORDER_HOVER,
        (Click::Remove(0), _) => ui_theme::BORDER_GOLD,
        (Click::Remove(_), _) => ui_theme::BORDER_PANEL,
        (Click::CancelCombat, _) => ui_theme::BORDER_PANEL,
    }
}

fn draw(commands: &mut Commands, v: &View, font: Option<Handle<Font>>, bold: Option<Handle<Font>>) {
    let paint = Paint {
        scale: layout::scale(v.screen.x, v.screen.y),
        font,
        bold,
        ..default()
    };
    let root = |w: f32, h: f32, top: f32| {
        (
            Root,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px((v.screen.x - w * paint.scale) * 0.5),
                top: Val::Px(top),
                width: paint.px(w),
                height: paint.px(h),
                ..default()
            },
            // Over SWTOR's interface, under the windows.
            GlobalZIndex(4),
        )
    };
    if v.paused {
        let (w, h) = layout::BANNER;
        commands
            .spawn((
                root(w, h, layout::BANNER_TOP * paint.scale),
                bevy::ui::FocusPolicy::Pass,
            ))
            .with_children(|b| banner(b, &paint, v));
    }
    let top = strip_rect(v.screen, v.low)[1] * v.screen.y;
    commands
        .spawn(root(layout::WIDTH, layout::HEIGHT, top))
        .with_children(|b| strip(b, &paint, v));
}

/// The navy behind text that stands on the world. Bluer than a panel, since
/// the world shows through.
pub(super) const BAND: Color = Color::srgb(0.02, 0.075, 0.15);

/// A gradient from side to side that is clear at both ends.
pub(super) fn fading(color: Color, solid_from: f32) -> BackgroundGradient {
    let clear = color.with_alpha(0.0);
    let half = color.with_alpha(color.alpha() * 0.6);
    BackgroundGradient::from(LinearGradient::to_right(vec![
        ColorStop::percent(clear, 0.0),
        ColorStop::percent(half, solid_from * 0.45),
        ColorStop::percent(color, solid_from),
        ColorStop::percent(color, 100.0 - solid_from),
        ColorStop::percent(half, 100.0 - solid_from * 0.45),
        ColorStop::percent(clear, 100.0),
    ]))
}

/// The pause as SWTOR shows its notices: gold capitals on a dark band that
/// fades at both sides, between two thin gold lines.
fn banner(to: &mut Parent, paint: &Paint, v: &View) {
    let (w, h) = layout::BANNER;
    let mid = w * 0.5;
    let band = BAND.with_alpha(0.9);
    to.spawn((paint.place(0.0, 0.0, w, h), fading(band, 32.0)));
    for (y, inset) in [(0.0, 60.0), (h - 1.0, 60.0)] {
        to.spawn((
            Node {
                height: Val::Px(1.0),
                ..paint.place(inset, y, w - inset * 2.0, 1.0)
            },
            fading(ui_theme::BORDER_GOLD, 40.0),
        ));
    }
    to.spawn(Node {
        justify_content: JustifyContent::Center,
        align_items: AlignItems::Center,
        ..paint.place(0.0, 6.0, w, 38.0)
    })
    .with_children(|b| {
        b.spawn((
            Text::new("PAUSED"),
            ui_theme::text_font(bold(paint), 30.0 * paint.scale),
            TextColor(ui_theme::TEXT_HEADER_GOLD),
            LetterSpacing::Px(7.0 * paint.scale),
            shadow(paint),
        ));
    });
    let hint = if v.resume.is_empty() {
        "Actions line up while the fight waits".to_string()
    } else {
        format!("Press {} to resume", v.resume)
    };
    let tone = ui_theme::TEXT_COUNT;
    paint.write(to, (mid, 57.0, w), Middle, hint, 15.0, tone, false);
}

pub(super) fn bold(paint: &Paint) -> Option<&Handle<Font>> {
    paint.bold.as_ref().or(paint.font.as_ref())
}

pub(super) fn shadow(paint: &Paint) -> TextShadow {
    TextShadow {
        offset: Vec2::splat((1.5 * paint.scale).max(1.0)),
        color: Color::BLACK.with_alpha(0.85),
    }
}

/// A steel tray with bright corners. The right ones are left out where
/// another tray joins it.
fn tray(to: &mut Parent, paint: &Paint, (x, y, w, h): (f32, f32, f32, f32), joined: bool) {
    to.spawn((
        Node {
            border: UiRect::all(Val::Px(1.0)),
            border_radius: ui_theme::radius(ui_theme::RADIUS_SM),
            ..paint.place(x, y, w, h)
        },
        ui_theme::panel_gradient(),
        BorderColor::all(ui_theme::BORDER_PANEL),
        ui_theme::card_shadow(),
    ));
    let thick = Val::Px((2.0 * paint.scale).max(1.0));
    let arm = 12.0;
    for (left, top) in [(true, true), (true, false), (false, true), (false, false)] {
        if joined && !left {
            continue;
        }
        let on = |yes: bool| if yes { thick } else { Val::ZERO };
        to.spawn((
            Node {
                border: UiRect {
                    left: on(left),
                    right: on(!left),
                    top: on(top),
                    bottom: on(!top),
                },
                ..paint.place(
                    if left { x } else { x + w - arm },
                    if top { y } else { y + h - arm },
                    arm,
                    arm,
                )
            },
            BorderColor::all(ui_theme::BORDER_ACCENT),
        ));
    }
}

/// Which way a chevron points.
#[derive(Clone, Copy)]
pub(super) enum Point {
    Up,
    Right,
    Down,
}

/// A chevron with its middle at a place: two sides of a square, turned.
pub(super) fn chevron(
    to: &mut Parent,
    paint: &Paint,
    (x, y): (f32, f32),
    side: f32,
    point: Point,
    color: Color,
) {
    let thick = Val::Px((2.5 * paint.scale).max(1.5));
    let turn = match point {
        Point::Up => -45.0,
        Point::Right => 45.0,
        Point::Down => 135.0,
    };
    to.spawn((
        Node {
            border: UiRect {
                top: thick,
                right: thick,
                ..default()
            },
            ..paint.place(x - side * 0.5, y - side * 0.5, side, side)
        },
        UiTransform::from_rotation(Rot2::degrees(turn)),
        BorderColor::all(color),
    ));
}

/// Three points that brighten toward the next action.
fn points(to: &mut Parent, paint: &Paint, middle: f32) {
    for (n, alpha) in [0.3, 0.6, 1.0].into_iter().enumerate() {
        let x = layout::BAR_W - layout::POINT - 1.5 + n as f32 * 8.0;
        let color = ui_theme::BORDER_ACCENT.with_alpha(alpha);
        chevron(to, paint, (x, middle), 11.0, Point::Right, color);
    }
}

/// The square of a quickbar slot, whose border is its steel rim.
pub(super) fn slot_node(paint: &Paint, x: f32, y: f32, size: f32) -> Node {
    Node {
        border: UiRect::all(Val::Px((2.0 * paint.scale).max(1.0))),
        border_radius: ui_theme::radius(ui_theme::RADIUS_SM * paint.scale.max(0.7)),
        align_items: AlignItems::Center,
        justify_content: JustifyContent::Center,
        overflow: Overflow::clip(),
        ..paint.place(x, y, size, size)
    }
}

/// How dark a slot's lower edge gets, and how light its upper one, over the
/// icon.
const SHADE: f32 = 0.10;
const SHINE: f32 = 0.015;

/// What a slot shows: the icon, or the name when there is none, with light
/// on its upper half. `light` under 1 darkens it.
pub(super) fn slot_face(
    to: &mut Parent,
    paint: &Paint,
    size: f32,
    name: &str,
    icon: Option<&Handle<Image>>,
    light: f32,
) {
    let full = || Node {
        position_type: PositionType::Absolute,
        width: Val::Percent(100.0),
        height: Val::Percent(100.0),
        ..default()
    };
    match icon {
        Some(icon) => {
            let tint = Color::srgb(light, light, light);
            to.spawn((ImageNode::new(icon.clone()).with_color(tint), full()));
        }
        None => {
            to.spawn((
                Text::new(name),
                ui_theme::text_font(paint.font.as_ref(), size * 0.19 * paint.scale),
                TextColor(ui_theme::TEXT_PRIMARY.with_alpha(light)),
                TextLayout::justify(Justify::Center),
            ));
        }
    }
    to.spawn((
        full(),
        BackgroundGradient::from(LinearGradient::to_bottom(vec![
            ColorStop::percent(Color::WHITE.with_alpha(SHINE), 0.0),
            ColorStop::percent(Color::WHITE.with_alpha(SHINE * 0.3), 46.0),
            ColorStop::percent(Color::BLACK.with_alpha(0.0), 48.0),
            ColorStop::percent(Color::BLACK.with_alpha(SHADE), 100.0),
        ])),
    ));
}

/// A number in a slot's corner.
pub(super) fn corner(to: &mut Parent, paint: &Paint, text: String, size: f32) {
    to.spawn((
        Text::new(text),
        ui_theme::text_font(bold(paint), size * paint.scale),
        TextColor(ui_theme::TEXT_PRIMARY),
        shadow(paint),
        Node {
            position_type: PositionType::Absolute,
            right: paint.px(3.0),
            bottom: paint.px(1.0),
            ..default()
        },
    ));
}

/// One place of the line, as a quickbar slot: a steel rim, a dark well, the
/// icon, and its number in the corner. An empty first place shows the basic
/// attack that goes on meanwhile, darkened; a click does nothing to it.
fn slot(to: &mut Parent, paint: &Paint, n: usize, action: Option<&Cell>, auto: Option<&Cell>) {
    let (x, y, size) = layout::cell(n);
    let node = slot_node(paint, x, y, size);
    let well = BackgroundColor(ui_theme::INPUT_BG);
    let Some(action) = action else {
        let mut made = to.spawn((node, well, BorderColor::all(ui_theme::BORDER_SUBTLE)));
        if let Some(auto) = auto.filter(|_| n == 0) {
            made.with_children(|b| {
                slot_face(b, paint, size, &auto.name, auto.icon.as_ref(), 0.45);
            });
        }
        return;
    };
    let click = Click::Remove(n);
    let rim = BorderColor::all(border_of(click, false));
    let mut made = to.spawn((Button, click, node, well, rim));
    if n == 0 {
        made.insert(ui_theme::gold_glow());
    }
    made.with_children(|b| {
        slot_face(b, paint, size, &action.name, action.icon.as_ref(), 1.0);
        if n > 0 {
            corner(b, paint, (n + 1).to_string(), 13.0);
        }
    });
}

fn strip(to: &mut Parent, paint: &Paint, v: &View) {
    use layout::*;
    let top = NEXT - BAR_H;
    tray(to, paint, (0.0, top, BAR_W + 4.0, BAR_H), true);
    points(to, paint, top + BAR_H * 0.5);
    tray(to, paint, (BAR_W, 0.0, NEXT, NEXT), false);
    let named = match v.cells.first() {
        Some(next) => Some((next, ui_theme::TEXT_HEADER_GOLD)),
        None => v.auto.as_ref().map(|a| (a, ui_theme::TEXT_COUNT)),
    };
    if let Some((next, tone)) = named {
        // A band under the name, so it can be read over a bright place.
        let band = BAND.with_alpha(0.88);
        to.spawn((
            paint.place(0.0, 0.0, BAR_W, top - 2.0),
            BackgroundGradient::from(LinearGradient::to_right(vec![
                ColorStop::percent(band.with_alpha(0.0), 0.0),
                ColorStop::percent(band, 60.0),
                ColorStop::percent(band, 100.0),
            ])),
        ));
        let at = (BAR_W - 10.0, (top - 2.0) * 0.5, BAR_W - 20.0);
        paint.write(to, at, Right, next.name.clone(), 15.0, tone, true);
    }
    for n in 0..CAPACITY {
        slot(to, paint, n, v.cells.get(n), v.auto.as_ref());
    }

    let kind = ui_theme::ButtonKind::Secondary;
    let (fill, _, tone) = ui_theme::button_colors(kind, true);
    to.spawn((
        Button,
        Click::CancelCombat,
        Node {
            border: UiRect::all(Val::Px(1.0)),
            border_radius: ui_theme::radius(ui_theme::RADIUS_SM),
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            ..paint.place(0.0, NEXT + GAP, WIDTH, BUTTON)
        },
        BackgroundColor(fill),
        BorderColor::all(border_of(Click::CancelCombat, false)),
        ui_theme::button_gradient(kind),
        ui_theme::card_shadow(),
    ))
    .with_children(|b| {
        b.spawn((
            Text::new("CANCEL COMBAT"),
            ui_theme::text_font(bold(paint), 15.0 * paint.scale),
            TextColor(tone),
            LetterSpacing::Px(1.5 * paint.scale),
            shadow(paint),
        ));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_strip_stays_on_the_screen_and_its_cells_inside_it() {
        for (w, h) in [
            (1280, 720),
            (1920, 1080),
            (2560, 1440),
            (3840, 2160),
            (1280, 800),
        ] {
            let screen = Vec2::new(w as f32, h as f32);
            let banner =
                (layout::BANNER_TOP + layout::BANNER.1) * layout::scale(screen.x, screen.y);
            for low in [false, true] {
                let r = strip_rect(screen, low);
                assert!(r.iter().all(|v| (0.0..=1.0).contains(v)), "{w}x{h}: {r:?}");
                assert!(
                    banner < r[1] * screen.y,
                    "{w}x{h}: the banner is over the strip"
                );
            }
        }
        for n in 0..CAPACITY {
            let (x, y, size) = layout::cell(n);
            assert!(x >= layout::PAD - 0.01 && x + size <= layout::WIDTH, "{n}");
            assert!(y >= 0.0 && y + size <= layout::NEXT, "{n}");
        }
    }

    #[test]
    fn later_actions_stand_further_from_the_next_one() {
        for n in 1..CAPACITY {
            let (near, far) = (layout::cell(n - 1), layout::cell(n));
            assert!(far.0 + far.2 < near.0, "{n}");
        }
    }

    fn cells(n: usize) -> Vec<Cell> {
        (0..n)
            .map(|i| Cell {
                name: format!("Ability {i}"),
                icon: None,
            })
            .collect()
    }

    #[test]
    fn each_waiting_action_can_be_clicked_away() {
        for n in 0..=CAPACITY {
            let mut world = World::new();
            let view = View {
                screen: Vec2::new(1920.0, 1080.0),
                low: true,
                paused: true,
                resume: "Space".into(),
                cells: cells(n),
                auto: cells(1).pop(),
            };
            draw(&mut world.commands(), &view, None, None);
            world.flush();
            let mut q = world.query::<&Click>();
            let clicks: Vec<_> = q.iter(&world).copied().collect();
            let mut want: Vec<_> = (0..n).map(Click::Remove).collect();
            want.push(Click::CancelCombat);
            assert_eq!(clicks, want);
        }
    }
}
