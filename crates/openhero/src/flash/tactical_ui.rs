//! The tactical style's pause banner and its strip of lined-up actions.
//!
//! The arrangement is KOTOR's: the next action stands in a large box, the
//! ones after it wait in a bar that points into it, nearest first, and
//! CANCEL COMBAT is underneath. The look is OpenHero's own theme
//! (`ui_theme`, `docs/DOCKED-BEVY-PANELS.md`), with the abilities' icons
//! from the player's install.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use input::options::CombatStyle;
use play::queue::Press;
use play::tactical::CAPACITY;

use super::kit::{Middle, Paint, Parent};
use super::{GameUiFont, Overlay, ui_theme};

/// Every position, in design units: one is a pixel on a 1920 by 1080 screen.
mod layout {
    use super::CAPACITY;

    pub const SCREEN: (f32, f32) = (1920.0, 1080.0);
    /// How far the strip's lower edge is from the screen's.
    pub const FROM_BOTTOM: f32 = 290.0;
    pub const BANNER_TOP: f32 = 130.0;
    pub const BANNER: (f32, f32) = (420.0, 64.0);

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
        // The second action is the one nearest the large box.
        let x = BAR_W - POINT - PAD - n as f32 * CELL - (n - 1) as f32 * GAP;
        (x, (NEXT - CELL) * 0.5, CELL)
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
    paused: bool,
    /// The key that goes on with the fight.
    resume: String,
    cells: Vec<Cell>,
}

#[derive(Default)]
pub(super) struct Drawn {
    view: Option<View>,
    waiting_since: Option<Instant>,
    icons: HashMap<String, Option<Handle<Image>>>,
}

type Clicked = (Changed<Interaction>, With<Click>);

/// Answers clicks on the strip, then draws it if what it shows has changed.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(super) fn update(
    mut commands: Commands,
    mut game: ResMut<crate::Game>,
    mut overlay: Option<ResMut<Overlay>>,
    windows: Query<&Window, With<PrimaryWindow>>,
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
    let covered = overlay
        .as_deref()
        .is_some_and(|o| !o.shown || o.modal_open());
    // An action used at once is in the line for a single frame, which would
    // only flicker.
    let waiting = !g.tactical.orders.is_empty();
    let since = drawn.waiting_since.filter(|_| waiting);
    drawn.waiting_since = since.or_else(|| waiting.then(Instant::now));
    let settled = g.tactical.paused || since.is_some_and(|t| t.elapsed() > SETTLE);
    let fighting = g.world.unit(sim::demo::PLAYER).is_some_and(|u| u.in_combat);
    let shows = g.style == CombatStyle::Tactical
        && (g.tactical.paused || fighting || (waiting && settled))
        && !covered
        && loading.is_empty()
        && !crate::charselect::active()
        && !g.menu.open
        && !g.flash_prefs_open
        && !g.creating
        && g.talk.is_none();
    let view = windows.single().ok().filter(|_| shows).map(|w| View {
        screen: Vec2::new(w.width(), w.height()),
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
                    let icon = install.as_deref().filter(|_| !text.icon.is_empty());
                    Cell {
                        name: text.name.to_string(),
                        icon: icon.and_then(|install| {
                            drawn
                                .icons
                                .entry(text.icon.to_string())
                                .or_insert_with_key(|icon| {
                                    super::wardrobe_ui::load_icon(&install.0, icon)
                                        .map(|i| images.add(i))
                                })
                                .clone()
                        }),
                    }
                }
            })
            .collect(),
    });
    if view == drawn.view {
        return;
    }
    for root in &roots {
        commands.entity(root).despawn();
    }
    if let Some(o) = overlay.as_deref_mut() {
        o.tactical_strip = view.as_ref().map(|v| strip_rect(v.screen));
    }
    if let Some(v) = &view {
        draw(&mut commands, v, fonts.0.0.clone(), fonts.1.0.clone());
    }
    drawn.view = view;
}

/// The strip's place as shares of the screen: left, top, right, bottom.
fn strip_rect(screen: Vec2) -> [f32; 4] {
    let s = layout::scale(screen.x, screen.y);
    let (w, h) = (layout::WIDTH * s, layout::HEIGHT * s);
    let left = (screen.x - w) * 0.5;
    let top = screen.y - layout::FROM_BOTTOM * s - h;
    [
        left / screen.x,
        top / screen.y,
        (left + w) / screen.x,
        (top + h) / screen.y,
    ]
}

/// Whether the mouse, in shares of the screen, is over the strip.
pub(super) fn covers(o: &Overlay, x: f32, y: f32) -> bool {
    o.tactical_strip
        .is_some_and(|[l, t, r, b]| (l..=r).contains(&x) && (t..=b).contains(&y))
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
        (Click::CancelCombat, _) => ui_theme::BORDER_DANGER,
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
    let top = strip_rect(v.screen)[1] * v.screen.y;
    commands
        .spawn(root(layout::WIDTH, layout::HEIGHT, top))
        .with_children(|b| strip(b, &paint, v));
}

fn banner(to: &mut Parent, paint: &Paint, v: &View) {
    let (w, h) = layout::BANNER;
    let mut plate = plate(paint, 0.0, 0.0, w, h);
    plate.2 = BorderColor::all(ui_theme::BORDER_GOLD);
    to.spawn((plate, ui_theme::panel_gradient()));
    let hint = if v.resume.is_empty() {
        "Actions line up while the fight waits".to_string()
    } else {
        format!("{} to resume", v.resume)
    };
    let mid = w * 0.5;
    let gold = ui_theme::TEXT_HEADER_GOLD;
    paint.write(to, (mid, 22.0, w), Middle, "PAUSED", 22.0, gold, true);
    let muted = ui_theme::TEXT_COUNT;
    paint.write(to, (mid, 46.0, w), Middle, hint, 14.0, muted, false);
}

/// A rounded, bordered box at a place of the body.
fn plate(paint: &Paint, x: f32, y: f32, w: f32, h: f32) -> (Node, BackgroundColor, BorderColor) {
    (
        Node {
            border: UiRect::all(Val::Px(1.0)),
            border_radius: ui_theme::radius(ui_theme::RADIUS_LG * paint.scale.max(0.5)),
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            overflow: Overflow::clip(),
            ..paint.place(x, y, w, h)
        },
        BackgroundColor(ui_theme::PANEL_BG),
        BorderColor::all(ui_theme::BORDER_PANEL),
    )
}

fn strip(to: &mut Parent, paint: &Paint, v: &View) {
    use layout::*;
    let middle = NEXT * 0.5;
    to.spawn((
        plate(paint, 0.0, (NEXT - BAR_H) * 0.5, BAR_W, BAR_H),
        ui_theme::panel_gradient(),
    ));
    // The point that leads the waiting actions into the next one.
    let arrow = ui_theme::BORDER_ACCENT;
    let x = BAR_W - POINT * 0.5 - 2.0;
    paint.write(to, (x, middle, POINT), Middle, ">", 26.0, arrow, true);
    let mut next = plate(paint, BAR_W, 0.0, NEXT, NEXT);
    next.2 = BorderColor::all(ui_theme::BORDER_GOLD);
    to.spawn((next, ui_theme::panel_gradient(), ui_theme::gold_glow()));

    for n in 0..CAPACITY {
        let (x, y, size) = cell(n);
        let mut node = plate(paint, x, y, size, size);
        node.0.border_radius = ui_theme::radius(ui_theme::RADIUS_MD * paint.scale.max(0.5));
        node.1 = BackgroundColor(ui_theme::INPUT_BG);
        let Some(action) = v.cells.get(n) else {
            node.2 = BorderColor::all(ui_theme::BORDER_SUBTLE);
            to.spawn(node);
            continue;
        };
        let click = Click::Remove(n);
        node.2 = BorderColor::all(border_of(click, false));
        to.spawn((Button, click, node))
            .with_children(|b| match &action.icon {
                Some(icon) => {
                    b.spawn((
                        ImageNode::new(icon.clone()),
                        Node {
                            width: Val::Percent(100.0),
                            height: Val::Percent(100.0),
                            ..default()
                        },
                    ));
                }
                None => {
                    b.spawn((
                        Text::new(action.name.clone()),
                        ui_theme::text_font(paint.font.as_ref(), size * 0.2 * paint.scale),
                        TextColor(ui_theme::TEXT_PRIMARY),
                        TextLayout::justify(Justify::Center),
                    ));
                }
            });
    }

    let kind = ui_theme::ButtonKind::Danger;
    let (fill, _, tone) = ui_theme::button_colors(kind, true);
    let mut node = plate(paint, 0.0, NEXT + GAP, WIDTH, BUTTON);
    node.1 = BackgroundColor(fill);
    node.2 = BorderColor::all(border_of(Click::CancelCombat, false));
    to.spawn((
        Button,
        Click::CancelCombat,
        node,
        ui_theme::button_gradient(kind),
    ))
    .with_children(|b| {
        b.spawn((
            Text::new("CANCEL COMBAT"),
            ui_theme::text_font(
                paint.bold.as_ref().or(paint.font.as_ref()),
                16.0 * paint.scale,
            ),
            TextColor(tone),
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
            let r = strip_rect(screen);
            assert!(r.iter().all(|v| (0.0..=1.0).contains(v)), "{w}x{h}: {r:?}");
            let banner =
                (layout::BANNER_TOP + layout::BANNER.1) * layout::scale(screen.x, screen.y);
            assert!(
                banner < r[1] * screen.y,
                "{w}x{h}: the banner is over the strip"
            );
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
                paused: true,
                resume: "Space".into(),
                cells: cells(n),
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
