//! SWTOR's Escape menu, Abilities window and vendor window, in Bevy UI inside
//! SWTOR's own window frame, as the character sheet is ([`super::sheet_ui`]).
//!
//! What the player does goes out as the commands SWTOR's movies send
//! ([`Overlay::local_commands`]). The few buttons that stay inside the movie
//! in SWTOR (Tutorials, Preferences and Interface Editor) act here.

mod draw;
mod layout;

use std::collections::HashMap;
use std::time::{Duration, Instant};

use bevy::input::ButtonState;
use bevy::input::keyboard::KeyboardInput;
use bevy::input::mouse::AccumulatedMouseScroll;
use bevy::prelude::*;
use bevy::ui::{ComputedNode, ComputedStackIndex, UiGlobalTransform};
use bevy::window::PrimaryWindow;
use flash_hud::Value;
use flash_hud::custom_menu::{CustomMenuState, MenuAnchor, MenuSpec};
use flash_hud::hsl_enums as con;

use super::docks::{modern_window_covers, modern_window_dock_frac, modern_window_shell_spec};
use super::inventory_ui::PlayerInventory;
use super::kit::{self, Paint, Tip};
use super::sheet_ui::{self, SheetState};
use super::vendor::VendorSession;
use super::{Feed, Overlay, Slot, custom_menus, ui_theme};

/// The frames' custom menu ids.
pub(crate) const ESCAPE_ID: &str = "openhero_escape";
pub(crate) const ABILITIES_ID: &str = "openhero_abilities";
pub(crate) const VENDOR_ID: &str = "openhero_vendor";
pub(crate) const IDS: [&str; 3] = [ESCAPE_ID, ABILITIES_ID, VENDOR_ID];

/// The rebuilt SWTOR windows, which leave the keyboard to the game.
pub(crate) const GAME_KEY_IDS: [&str; 5] = [
    sheet_ui::CHARACTER_ID,
    sheet_ui::INVENTORY_ID,
    ESCAPE_ID,
    ABILITIES_ID,
    VENDOR_ID,
];

/// How far the mouse goes with the button held before an icon comes along,
/// in physical pixels.
const DRAG_START: f32 = 6.0;
/// Two clicks this close together are a double click.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
const LONGEST_TEXT: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Win {
    Escape,
    Abilities,
    Vendor,
}

impl Win {
    const ALL: [Win; 3] = [Win::Escape, Win::Abilities, Win::Vendor];

    pub(crate) fn id(self) -> &'static str {
        IDS[self as usize]
    }

    /// A vendor's window has the vendor's name instead.
    fn title(self) -> &'static str {
        ["OPTIONS", "ABILITIES", "VENDOR"][self as usize]
    }
}

/// The frame of one of the windows, sized for a 1080p stage until it opens.
pub(crate) fn shell_spec(id: &str) -> Option<MenuSpec> {
    let win = Win::ALL.into_iter().find(|w| w.id() == id)?;
    let size = layout::frame_size(win, Vec2::new(1920.0, 1080.0));
    Some(modern_window_shell_spec(id, win.title(), size.to_array()))
}

/// Sizes a window's frame for the stage, keeps it on the stage and gives it
/// its title. A frame that changed is built again as it opens.
fn fit(o: &mut Overlay, win: Win, title: &str) {
    let stage = sheet_ui::stage(o);
    let size = layout::frame_size(win, stage);
    let Some(spec) = o.windows.custom_spec_mut(win.id()) else {
        return;
    };
    let room = (stage - size).max(Vec2::ZERO);
    let moved = spec.anchor.alignment == MenuAnchor::top_left(0.0, 0.0).alignment;
    let anchor = if moved {
        MenuAnchor::top_left(
            spec.anchor.x.clamp(0.0, room.x),
            spec.anchor.y.clamp(0.0, room.y),
        )
    } else {
        // The vendor stands left of the middle, where the bag opens.
        let aside = if win == Win::Vendor {
            layout::ASIDE
        } else {
            0.0
        };
        MenuAnchor::centered(-aside.min(room.x * 0.5), 0.0)
    };
    if spec.size == size.to_array()
        && spec.title == title
        && (spec.anchor.x, spec.anchor.y) == (anchor.x, anchor.y)
    {
        return;
    }
    spec.size = size.to_array();
    spec.anchor = anchor;
    spec.title = title.to_string();
    o.windows
        .set_custom_state(win.id(), CustomMenuState::Registered);
}

pub(crate) fn is_open(o: &Overlay, win: Win) -> bool {
    o.windows.is_open(win.id())
}

fn set_open_as(o: &mut Overlay, win: Win, open: bool, title: &str) {
    if is_open(o, win) == open {
        return;
    }
    if open {
        custom_menus::register_builtins(o);
        fit(o, win, title);
        if win != Win::Escape {
            set_open(o, Win::Escape, false);
        }
    }
    o.windows.toggle(win.id(), &o.thread);
    crate::ui_sound::request(if open {
        "play_gui_interface_generalwindowopen"
    } else {
        "play_gui_interface_generalwindowclose"
    });
}

/// Opens or closes the Escape menu or the Abilities window. The vendor
/// window follows [`VendorSession::open`].
pub(crate) fn set_open(o: &mut Overlay, win: Win, open: bool) {
    set_open_as(o, win, open, win.title());
}

pub(crate) fn toggle(o: &mut Overlay, win: Win) {
    let open = !is_open(o, win);
    set_open(o, win, open);
}

/// Whether the window's contents are on the screen. Dialogs hide them, but
/// the Escape menu shows over everything.
fn shows(o: &Overlay, win: Win) -> bool {
    is_open(o, win) && o.shown && (win == Win::Escape || !o.modal_open())
}

/// Whether one of the windows' insides covers this point (screen fractions).
pub(super) fn covers(o: &Overlay, x: f32, y: f32) -> bool {
    Win::ALL
        .into_iter()
        .any(|w| shows(o, w) && modern_window_covers(o, w.id(), x, y))
}

/// The height a rebuilt window is drawn at: the one used last is on top, and
/// the Escape menu is over them all.
pub(super) fn height(o: &Overlay, id: &str) -> i32 {
    if id == ESCAPE_ID {
        return 29;
    }
    let above = o
        .windows
        .escape_stack()
        .iter()
        .rev()
        .take_while(|x| *x != id)
        .filter(|x| *x != ESCAPE_ID && GAME_KEY_IDS.contains(&x.as_str()))
        .count();
    20 - above as i32
}

/// The rebuilt window that gets the mouse at this point: the highest whose
/// inside is there.
pub(super) fn on_top(o: &Overlay, at: Vec2) -> Option<&'static str> {
    GAME_KEY_IDS
        .into_iter()
        .filter(|id| match Win::ALL.into_iter().find(|w| w.id() == *id) {
            Some(win) => shows(o, win),
            None => o.windows.is_open(id) && !o.modal_open(),
        })
        .filter(|id| modern_window_covers(o, id, at.x, at.y))
        .max_by_key(|id| height(o, id))
}

/// The mouse as a part of the screen, as the frames' places are given.
pub(super) fn cursor_part(window: &Window) -> Option<Vec2> {
    let size = Vec2::new(window.width().max(1.0), window.height().max(1.0));
    window.cursor_position().map(|c| c / size)
}

/// The buttons of the Escape menu, from top to bottom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Entry {
    Update,
    Tutorials,
    Preferences,
    Editor,
    Save,
    Load,
    Mods,
    Logout,
    Quit,
}

const MENU: [(Entry, &str); 9] = [
    (Entry::Update, "LATEST UPDATE"),
    (Entry::Tutorials, "TUTORIALS"),
    (Entry::Preferences, "PREFERENCES"),
    (Entry::Editor, "INTERFACE EDITOR"),
    (Entry::Save, "SAVE GAME"),
    (Entry::Load, "LOAD GAME"),
    (Entry::Mods, "MOD MANAGER"),
    (Entry::Logout, "EXIT TO MAIN MENU"),
    (Entry::Quit, "QUIT GAME"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Page {
    #[default]
    Sale,
    Buyback,
    Repair,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pull {
    Category,
    Filter,
    Sort,
}

const FILTERS: [&str; 2] = ["Show All", "Affordable"];
const SORTS: [&str; 3] = ["Sort by Name", "Sort by Price", "Sort by Quality"];
/// The Abilities window's groups after the combat style's own.
const OTHER_GROUPS: [&str; 4] = ["General", "Legacy", "Pets", "Mounts"];

/// What a click does, and what the mouse is over.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Act {
    /// Takes the mouse and does nothing.
    Block,
    Menu(Entry),
    Ability(u32),
    Search,
    Open(Pull),
    Pick(Pull, usize),
    Page(Page),
    /// A row of the vendor window, by the item's id.
    Offer(u32),
    Buyback(u32),
    Repair(u32),
    RepairAll,
    SellJunk,
    /// The bar beside the list.
    Track,
    /// SWTOR has this and OpenHero nothing behind it yet.
    Missing(&'static str),
}

/// A part of a window that takes the mouse.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
struct Part(Win, Act);

/// The border a node has while the mouse is elsewhere.
#[derive(Component, Clone, Copy)]
struct Rim(Color);

#[derive(Component)]
pub(crate) struct Root;

/// The tooltip, and the icon a drag carries.
#[derive(Component)]
pub(crate) struct Loose;

#[derive(Debug, Clone, PartialEq)]
struct Drag {
    act: Act,
    icon: String,
}

#[derive(Resource, Default)]
pub(crate) struct WindowsState {
    roots: HashMap<Win, (Entity, u64)>,
    /// The first row shown, and the last it can be, of each window's list.
    first: HashMap<Win, (usize, usize)>,
    page: Page,
    filter: usize,
    sort: usize,
    pull: Option<Pull>,
    typing: bool,
    search: String,
    /// The vendor whose window was opened.
    vendor: Option<String>,
    tracking: Option<Win>,
    /// Where the button went down on a row.
    pressed: Option<(Drag, Vec2)>,
    drag: Option<Drag>,
    clicked: Option<(Act, Instant)>,
    icons: HashMap<String, Option<Handle<Image>>>,
    sprites: Option<HashMap<&'static str, Handle<Image>>>,
    tip: Option<(Tip, Entity)>,
    ghost: Option<Entity>,
}

impl WindowsState {
    fn first(&self, win: Win, len: usize, rows: usize) -> usize {
        let first = self.first.get(&win).map_or(0, |f| f.0);
        first.min(len.saturating_sub(rows))
    }
}

/// Sends a command as SWTOR's movies do.
fn send(o: &mut Overlay, name: &str, args: Vec<Value>) {
    o.local_commands.push((name.to_string(), args));
}

fn number(n: impl Into<f64>) -> Value {
    Value::Number(n.into())
}

/// A row of the vendor window.
#[derive(Debug, Clone, PartialEq)]
struct Row {
    act: Act,
    icon: String,
    name: String,
    quality: u32,
    price: u32,
    affordable: bool,
}

/// The rows of the open page, filtered and in order.
fn vendor_rows(
    vendor: &VendorSession,
    inventory: &PlayerInventory,
    credits: i64,
    (page, filter, sort): (Page, usize, usize),
) -> Vec<Row> {
    let row = |act, item: &flash_hud::panels::ItemEntry, price: u32| Row {
        act,
        icon: item.icon.clone(),
        name: item.name.clone(),
        quality: item.quality,
        price,
        affordable: credits >= i64::from(price),
    };
    let mut rows: Vec<Row> = match page {
        Page::Sale => vendor
            .offers
            .iter()
            .map(|x| row(Act::Offer(x.ui_id), &x.item, x.buy_price))
            .collect(),
        Page::Buyback => vendor
            .buyback
            .iter()
            .enumerate()
            .map(|(n, x)| {
                let id = super::vendor::VENDOR_BUYBACK_ID_BASE | n as u32;
                row(Act::Buyback(id), &x.item, x.price)
            })
            .collect(),
        Page::Repair if vendor.can_repair => inventory
            .damaged_equipped_items()
            .iter()
            .map(|(item, cost, _, _)| row(Act::Repair(item.id), item, *cost))
            .collect(),
        Page::Repair => Vec::new(),
    };
    rows.retain(|r| filter == 0 || r.affordable);
    match sort {
        1 => rows.sort_by_key(|r| r.price),
        2 => rows.sort_by_key(|r| r.quality),
        _ => rows.sort_by_cached_key(|r| r.name.to_lowercase()),
    }
    rows
}

/// The player's abilities the search finds, highest level first.
fn found<'a>(bar: &'a [Slot], search: &str) -> Vec<&'a Slot> {
    let search = search.trim().to_lowercase();
    let mut seen = std::collections::HashSet::new();
    let mut out: Vec<&Slot> = bar
        .iter()
        .filter(|s| s.id != 0 && !s.ability.name.is_empty())
        .filter(|s| s.ability.name.to_lowercase().contains(&search))
        .filter(|s| seen.insert(s.id))
        .collect();
    out.sort_by_key(|s| std::cmp::Reverse(s.ability.level));
    out
}

/// The windows' own nodes.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct Nodes<'w, 's> {
    roots: Query<
        'w,
        's,
        (
            &'static mut Node,
            &'static mut Visibility,
            &'static mut GlobalZIndex,
        ),
        (With<Root>, Without<Loose>),
    >,
    loose: Query<'w, 's, &'static mut Node, (With<Loose>, Without<Root>)>,
    parts: Query<
        'w,
        's,
        (
            Entity,
            &'static ComputedNode,
            &'static UiGlobalTransform,
            &'static ComputedStackIndex,
            &'static Part,
        ),
    >,
    rims: Query<
        'w,
        's,
        (
            Entity,
            &'static Rim,
            &'static mut BorderColor,
            Option<&'static mut MaterialNode<ui_theme::SwtorWidgetMaterial>>,
        ),
    >,
}

/// What the player's hands do this frame.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct Hands<'w, 's> {
    mouse: Res<'w, ButtonInput<MouseButton>>,
    keys: Res<'w, ButtonInput<KeyCode>>,
    wheel: Res<'w, AccumulatedMouseScroll>,
    typed: MessageReader<'w, 's, KeyboardInput>,
    windows: Query<'w, 's, &'static Window, With<PrimaryWindow>>,
}

/// What the windows read and do not change.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct Facts<'w> {
    feed: Res<'w, Feed>,
    inventory: Res<'w, PlayerInventory>,
    taxis: Option<Res<'w, crate::taxi::Taxis>>,
    install: Option<Res<'w, viewer::SharedInstall>>,
    ui_scale: Res<'w, UiScale>,
    font: Option<Res<'w, super::GameUiFont>>,
    bold: Option<Res<'w, super::render::GameUiFontBold>>,
    widgets: Option<Res<'w, super::ui_theme::SwtorWidgetHandles>>,
}

/// Keeps the vendor window and the trade with the vendor in step: the trade
/// opens the window, and closing either closes both.
fn follow_vendor(o: &mut Overlay, vendor: &mut VendorSession, state: &mut WindowsState) {
    let shown = is_open(o, Win::Vendor);
    if state.vendor.is_some() && !shown {
        // Closed by its button or by Escape. Closing twice does nothing.
        vendor.close(&o.thread);
        state.vendor = None;
    }
    let want = vendor.open.then(|| vendor.vendor_name.clone());
    if state.vendor == want {
        return;
    }
    set_open(o, Win::Vendor, false);
    if let Some(name) = &want {
        set_open_as(o, Win::Vendor, true, name);
        state.page = Page::Sale;
        (state.filter, state.sort, state.pull) = (0, 0, None);
        state.first.remove(&Win::Vendor);
    }
    state.vendor = want;
}

/// Runs the open windows: does what is clicked, dragged and typed, and draws
/// a window again when what it shows has changed.
#[allow(clippy::too_many_arguments)]
pub(super) fn update(
    mut commands: Commands,
    overlay: Option<ResMut<Overlay>>,
    mut game: ResMut<crate::Game>,
    mut state: ResMut<WindowsState>,
    mut sheet: ResMut<SheetState>,
    mut vendor: ResMut<VendorSession>,
    mut images: ResMut<Assets<Image>>,
    facts: Facts,
    mut nodes: Nodes,
    mut hands: Hands,
) {
    let Some(mut overlay) = overlay else { return };
    let o = &mut *overlay;
    let state = &mut *state;
    if is_open(o, Win::Abilities)
        && (!o.shown || game.talk.is_some() || game.creating || crate::charselect::active())
    {
        set_open(o, Win::Abilities, false);
    }
    follow_vendor(o, &mut vendor, state);

    for win in Win::ALL {
        if !is_open(o, win)
            && let Some((root, _)) = state.roots.remove(&win)
        {
            commands.entity(root).despawn();
            state.pull = None;
            state.first.remove(&win);
            if win == Win::Abilities {
                state.typing = false;
                state.search.clear();
            }
        }
    }
    let any = Win::ALL.into_iter().any(|w| shows(o, w));
    let (Some(install), Ok(window), true) = (facts.install.as_deref(), hands.windows.single(), any)
    else {
        for (_, mut shown, _) in &mut nodes.roots {
            shown.set_if_neq(Visibility::Hidden);
        }
        hands.typed.clear();
        if state.drag.take().is_some() {
            send(o, "cmdDragIconClear", vec![]);
        }
        (state.pressed, state.tracking, state.typing) = (None, None, false);
        let loose = [state.ghost.take(), state.tip.take().map(|t| t.1)];
        for entity in loose.into_iter().flatten() {
            commands.entity(entity).despawn();
        }
        if !Win::ALL.into_iter().any(|w| is_open(o, w)) {
            state.icons.clear();
        }
        (o.panel_typing, o.panel_drag) = (false, false);
        return;
    };
    if state.sprites.is_none() {
        state.sprites = Some(viewer_hud::uiart::load_sprites(
            &install.0,
            sheet_ui::SPRITES,
            &mut images,
        ));
    }

    // --- Where the windows are ---
    let ui = facts.ui_scale.0.max(0.1);
    let logical = Vec2::new(window.width(), window.height()) / ui;
    let mut scales: HashMap<Win, f32> = HashMap::new();
    for win in Win::ALL {
        if !is_open(o, win) {
            continue;
        }
        let root = state
            .roots
            .entry(win)
            .or_insert_with(|| (draw::spawn_root(&mut commands, win), 0))
            .0;
        let place = shows(o, win)
            .then(|| modern_window_dock_frac(o, win.id()))
            .flatten();
        let Ok((mut node, mut shown, mut z)) = nodes.roots.get_mut(root) else {
            continue;
        };
        let Some([left, top, right, bottom]) = place else {
            shown.set_if_neq(Visibility::Hidden);
            continue;
        };
        let part = |n: f32| Val::Percent(n * 100.0);
        let want = Node {
            left: part(left),
            top: part(top),
            width: part((right - left).max(0.001)),
            height: part((bottom - top).max(0.001)),
            ..node.clone()
        };
        node.set_if_neq(want);
        shown.set_if_neq(Visibility::Visible);
        z.set_if_neq(GlobalZIndex(height(o, win.id())));
        let inside = logical * Vec2::new(right - left, bottom - top);
        let scale = (inside / layout::design(win)).min_element().max(0.2);
        scales.insert(win, scale);
    }

    // --- What the player does ---
    let cursor = window.physical_cursor_position();
    let part = cursor_part(window);
    let top = part.and_then(|at| on_top(o, at));
    let hovered = nodes
        .parts
        .iter()
        .filter(|(_, _, _, _, p)| top == Some(p.0.id()) && scales.contains_key(&p.0))
        .filter(|(_, node, at, _, _)| cursor.is_some_and(|c| node.contains_point(**at, c)))
        .max_by_key(|(_, _, _, stack, _)| stack.0)
        .map(|(entity, _, _, _, part)| (entity, *part));
    let hot = hovered.map(|h| h.1.1);
    for (entity, rim, mut border, card) in &mut nodes.rims {
        let lit = hovered.is_some_and(|h| h.0 == entity) && state.drag.is_none();
        border.set_if_neq(BorderColor::all(if lit {
            ui_theme::BORDER_HOVER
        } else {
            rim.0
        }));
        // A row the shader outlines has no border of its own to light.
        if let (Some(mut card), Some(w)) = (card, facts.widgets.as_deref()) {
            card.set_if_neq(MaterialNode(w.card(lit).clone()));
        }
    }

    let left = MouseButton::Left;
    if hands.mouse.just_pressed(left) {
        state.typing = hot == Some(Act::Search);
        if !matches!(hot, Some(Act::Open(_) | Act::Pick(..))) {
            state.pull = None;
        }
        if let (Some((_, Part(win, act))), Some(at)) = (hovered, cursor) {
            o.windows.set_focused(win.id(), true);
            state.pressed =
                icon_of(act, &vendor, &facts.feed.bar).map(|icon| (Drag { act, icon }, at));
            if act == Act::Track {
                state.tracking = Some(win);
            }
            let twice = state
                .clicked
                .take()
                .is_some_and(|(a, t)| a == act && t.elapsed() < DOUBLE_CLICK);
            if twice && matches!(act, Act::Repair(_)) {
                use_row(act, false, o);
            } else {
                state.clicked = Some((act, Instant::now()));
            }
            click(act, state, o, &mut game);
        }
    }
    if hands.mouse.just_pressed(MouseButton::Right)
        && state.drag.is_none()
        && let Some(act) = hot
    {
        let alt = hands
            .keys
            .any_pressed([KeyCode::AltLeft, KeyCode::AltRight]);
        use_row(act, alt, o);
    }
    // An icon comes along once the mouse has moved.
    if let (Some((drag, from)), Some(at)) = (&state.pressed, cursor)
        && state.drag.is_none()
        && from.distance(at) > DRAG_START
    {
        let drag = drag.clone();
        begin_drag(drag.act, o, &vendor);
        state.drag = Some(drag);
    }
    if !hands.mouse.pressed(left) {
        state.tracking = None;
        let pressed = state.pressed.take();
        if let Some(drag) = state.drag.take() {
            let end = match (drag.act, sheet.bag_slot, top) {
                (Act::Offer(_) | Act::Buyback(_), Some(slot), _) => Drop::Bag(slot),
                (Act::Ability(_), _, None) if o.thread.cursor_over() => Drop::Hud,
                _ => Drop::Nowhere,
            };
            match end {
                Drop::Bag(slot) => send(
                    o,
                    "cmdDragIconEnd",
                    vec![number(slot), number(con::CON_DRAGGER_INVENTORY)],
                ),
                Drop::Hud => sheet.drop_on_hud(o),
                Drop::Nowhere => send(o, "cmdDragIconClear", vec![]),
            }
        } else if let Some((
            Drag {
                act: act @ Act::Ability(_),
                ..
            },
            _,
        )) = pressed
            && hot == Some(act)
        {
            use_row(act, false, o);
        }
    }
    o.panel_drag = state.drag.is_some();
    if let Some((_, Part(win, _))) = hovered
        && hands.wheel.delta.y != 0.0
        && let Some((first, last)) = state.first.get_mut(&win)
    {
        let next = *first as f32 - hands.wheel.delta.y.signum();
        *first = next.clamp(0.0, *last as f32) as usize;
    }
    if let (Some(win), Some(at)) = (state.tracking, cursor)
        && let Some((_, node, place, _, _)) = nodes
            .parts
            .iter()
            .find(|(.., p)| **p == Part(win, Act::Track))
        && let Some(p) = node.normalize_point(*place, at)
        && let Some((first, last)) = state.first.get_mut(&win)
    {
        *first = ((p.y + 0.5).clamp(0.0, 1.0) * *last as f32).round() as usize;
    }
    write(state, hands.typed.read());
    o.panel_typing = state.typing;

    // --- What they show ---
    let credits = facts
        .taxis
        .as_deref()
        .map_or(crate::taxi::START_CREDITS, crate::taxi::Taxis::credits);
    let rows = vendor_rows(
        &vendor,
        &facts.inventory,
        credits,
        (state.page, state.filter, state.sort),
    );
    let abilities = found(&facts.feed.bar, &state.search);
    let waits: HashMap<u32, i64> = facts
        .feed
        .cooldowns
        .iter()
        .map(|(id, ends, _)| (*id, (ends - facts.feed.clock.0 + 999).div_euclid(1000)))
        .filter(|(_, left)| *left > 0)
        .collect();
    for icon in rows
        .iter()
        .map(|r| &r.icon)
        .chain(abilities.iter().map(|s| &s.ability.icon))
    {
        if !icon.is_empty() && !state.icons.contains_key(icon) {
            let picture = super::wardrobe_ui::load_icon(&install.0, icon).map(|i| images.add(i));
            state.icons.insert(icon.clone(), picture);
        }
    }
    for (win, len, shown) in [
        (Win::Abilities, abilities.len(), layout::ABILITY_ROWS),
        (Win::Vendor, rows.len(), layout::VENDOR_ROWS),
    ] {
        let last = len.saturating_sub(shown);
        let first = state.first.entry(win).or_default();
        *first = (first.0.min(last), last);
    }
    let paint = |scale| Paint {
        scale,
        font: facts.font.as_deref().and_then(|f| f.0.clone()),
        bold: facts.bold.as_deref().and_then(|f| f.0.clone()),
        widgets: facts.widgets.as_deref().cloned(),
        ..default()
    };
    let mut drawn = Vec::new();
    for (win, scale) in &scales {
        let view = draw::View {
            state,
            abilities: &abilities,
            waits: &waits,
            style: game.menu.gameplay.chosen().advanced_name,
            rows: &rows,
            vendor: &vendor,
            inventory: &facts.inventory,
            credits,
            paint: paint(*scale),
        };
        let now = view.fingerprint(*win);
        if let Some((root, before)) = state.roots.get(win)
            && *before != now
        {
            commands
                .entity(*root)
                .despawn_children()
                .with_children(|root| view.draw(*win, root));
            drawn.push((*win, now));
        }
    }
    for (win, now) in drawn {
        if let Some(root) = state.roots.get_mut(&win) {
            root.1 = now;
        }
    }

    // The tooltip and the dragged icon follow the mouse.
    let at = cursor.map(|c| c / window.scale_factor() / ui);
    let scale = hovered
        .and_then(|(_, p)| scales.get(&p.0))
        .copied()
        .unwrap_or(1.0);
    let tip = (state.drag.is_none() && !hands.mouse.pressed(left))
        .then(|| hot.and_then(|act| draw::tip(act, &abilities, &vendor, &facts.inventory)))
        .flatten();
    if state.tip.as_ref().map(|t| &t.0) != tip.as_ref() {
        if let Some((_, entity)) = state.tip.take() {
            commands.entity(entity).despawn();
        }
        if let (Some(tip), Some(at)) = (tip, at) {
            let entity = paint(scale).spawn_tip(&mut commands, Loose, &tip, at, logical);
            state.tip = Some((tip, entity));
        }
    } else if let (Some((_, entity)), Some(at)) = (&state.tip, at)
        && let Ok(mut node) = nodes.loose.get_mut(*entity)
    {
        kit::place_tip(&mut node, at, logical);
    }
    match (&state.drag, state.ghost, at) {
        (Some(drag), None, Some(at)) => {
            let picture = state.icons.get(&drag.icon).cloned().flatten();
            state.ghost = Some(draw::spawn_ghost(&mut commands, picture, at));
        }
        (Some(_), Some(ghost), Some(at)) => {
            if let Ok(mut node) = nodes.loose.get_mut(ghost) {
                draw::place_ghost(&mut node, at);
            }
        }
        (None, Some(ghost), _) => {
            commands.entity(ghost).despawn();
            state.ghost = None;
        }
        _ => {}
    }
}

/// Where a dragged icon was let go.
enum Drop {
    Bag(u32),
    Hud,
    Nowhere,
}

/// The icon a part gives to a drag. A passive ability has no place on a bar.
fn icon_of(act: Act, vendor: &VendorSession, bar: &[Slot]) -> Option<String> {
    match act {
        Act::Ability(id) => bar
            .iter()
            .find(|s| s.id == id && !s.ability.is_passive)
            .map(|s| s.ability.icon.clone()),
        Act::Offer(id) => vendor.find_offer(id).map(|x| x.item.icon.clone()),
        Act::Buyback(id) => vendor.find_buyback(id).map(|x| x.icon),
        _ => None,
    }
}

fn begin_drag(act: Act, o: &mut Overlay, vendor: &VendorSession) {
    match act {
        Act::Ability(id) => send(
            o,
            "cmdDragIconBegin",
            vec![number(id), number(con::CON_DRAGGER_ABILITY_PANEL)],
        ),
        Act::Offer(id) => {
            let unique = vendor.find_offer(id).map_or(0, |x| x.unique_id);
            send(
                o,
                "cmdDragIconBeginWithAdditionalID",
                vec![
                    number(id),
                    number(unique),
                    number(con::CON_DRAGGER_VENDOR_SALE),
                ],
            );
        }
        Act::Buyback(id) => send(
            o,
            "cmdDragIconBeginWithAdditionalID",
            vec![
                number(id),
                number(id),
                number(con::CON_DRAGGER_VENDOR_BUYBACK),
            ],
        ),
        _ => {}
    }
}

/// Does what a right click asks. A left click uses an ability too.
fn use_row(act: Act, alt: bool, o: &mut Overlay) {
    match act {
        Act::Ability(id) => send(o, "cmdUseAbility", vec![number(id), number(0)]),
        // The host finds an offer by either of its two ids.
        Act::Offer(id) => send(
            o,
            "cmdVendorBuyItem",
            vec![
                number(id),
                number(id & !super::vendor::VENDOR_OFFER_ID_BASE),
                number(-1.0),
                Value::Bool(true),
            ],
        ),
        Act::Buyback(id) => send(
            o,
            "cmdUseItem",
            vec![number(id), Value::Bool(false), Value::Bool(alt)],
        ),
        Act::Repair(id) => send(o, "cmdVendorRepairItem", vec![number(id)]),
        _ => {}
    }
}

/// Does what a left click asks.
fn click(act: Act, state: &mut WindowsState, o: &mut Overlay, game: &mut crate::Game) {
    if matches!(
        act,
        Act::Menu(_) | Act::Open(_) | Act::Pick(..) | Act::Page(_) | Act::RepairAll | Act::SellJunk
    ) {
        crate::ui_sound::request("play_gui_interface_buttonclick");
    }
    match act {
        Act::Menu(entry) => choose(entry, o, game),
        Act::Open(pull) => state.pull = (state.pull != Some(pull)).then_some(pull),
        Act::Pick(pull, n) => {
            state.pull = None;
            match pull {
                Pull::Filter => state.filter = n,
                Pull::Sort => state.sort = n,
                Pull::Category => {}
            }
            state.first.remove(&Win::Vendor);
        }
        Act::Page(page) => {
            state.page = page;
            state.first.remove(&Win::Vendor);
        }
        Act::RepairAll => send(o, "cmdRequestVendorRepairAll", vec![]),
        Act::SellJunk => send(o, "cmdRequestVendorSellJunk", vec![]),
        _ => {}
    }
}

/// Does what a button of the Escape menu says. Every one closes the menu:
/// what it opens would stand under it.
fn choose(entry: Entry, o: &mut Overlay, game: &mut crate::Game) {
    set_open(o, Win::Escape, false);
    let save = |mode: &str| vec![Value::String(mode.into())];
    match entry {
        Entry::Update => {}
        Entry::Tutorials => o.thread.invoke("onRequestOpenTutorialWindow", vec![]),
        // `input::pointer` tells the movie.
        Entry::Preferences => game.flash_prefs_open = true,
        Entry::Editor => {
            o.layout_editor_open = true;
            o.thread
                .invoke("asInvokeOnToggleEditMode", vec![Value::Bool(true)]);
        }
        Entry::Save => send(o, "cmdOpenHeroSaveMenu", save("save")),
        Entry::Load => send(o, "cmdOpenHeroSaveMenu", save("load")),
        Entry::Mods => custom_menus::toggle_builtin_menu(o, custom_menus::MOD_MANAGER_ID),
        Entry::Logout => send(o, "cmdLogout", vec![]),
        Entry::Quit => send(o, "cmdQuitGame", vec![]),
    }
}

/// Puts what is typed in the search box.
fn write<'a>(state: &mut WindowsState, keys: impl Iterator<Item = &'a KeyboardInput>) {
    for key in keys {
        if !state.typing || key.state != ButtonState::Pressed {
            continue;
        }
        match key.key_code {
            KeyCode::Escape | KeyCode::Enter | KeyCode::NumpadEnter => state.typing = false,
            KeyCode::Backspace => {
                state.search.pop();
            }
            _ => {
                if let Some(typed) = &key.text {
                    let typed = typed.chars().filter(|c| !c.is_control());
                    let room = LONGEST_TEXT.saturating_sub(state.search.chars().count());
                    state.search.extend(typed.take(room));
                }
            }
        }
        state.first.remove(&Win::Abilities);
    }
}

#[cfg(test)]
mod tests;
