//! SWTOR's Escape menu, Abilities window and vendor window, in Bevy UI inside
//! SWTOR's own window frame, as the character sheet is ([`super::sheet_ui`]).
//!
//! What the player does goes out as the commands SWTOR's movies send
//! ([`Overlay::local_commands`]). The few buttons that stay inside the movie
//! in SWTOR (Tutorials, Preferences and Interface Editor) act here.

mod draw;
mod layout;
mod targets;

use std::collections::HashMap;
use std::time::{Duration, Instant};

use bevy::input::ButtonState;
use bevy::input::keyboard::KeyboardInput;
use bevy::prelude::*;
use bevy::ui::{ComputedNode, ComputedStackIndex, UiGlobalTransform};
use bevy::window::PrimaryWindow;
use flash_hud::Value;
use flash_hud::hsl_enums as con;
use input::options::WantedSize;
use swtor_world::currencies::Price;

use super::currencies::Purse;
use super::docks::{modern_window_covers, modern_window_dock_frac, rust_frame_spec_at};
use super::inventory_ui::PlayerInventory;
use super::kit::{self, Paint, Tip};
use super::retail_ui::{PointerState, RetailControl};
use super::sheet_ui::{self, SheetState};
use super::vendor::VendorSession;
use super::window_frame::{RustFrameAnchor, RustFrameChrome, RustFrameSpec, RustWindowFrames};
use super::{Feed, Overlay, Slot, custom_menus};
use crate::menu_focus::{
    Layer, MenuAct, MenuFocus, MenuHand, MenuPointer, MenuPress, MenuScroll, MenuTargets,
    MenuWindows, OpenWindow, ScrollBy, TargetId, TargetKey, WindowTraits, ids,
};
pub(crate) use targets::{RowOption, options_for, perform};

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

    /// How many rows its list shows.
    fn rows(self) -> usize {
        match self {
            Win::Escape => MENU.len(),
            Win::Abilities => layout::ABILITY_ROWS,
            Win::Vendor => layout::VENDOR_ROWS,
        }
    }

    /// A vendor's window has the vendor's name instead.
    fn title(self) -> &'static str {
        ["OPTIONS", "ABILITIES", "VENDOR"][self as usize]
    }
}

/// The frame of one of the windows, sized for a 1080p stage until it opens.
pub(crate) fn frame_spec(id: &str) -> Option<RustFrameSpec> {
    let win = Win::ALL.into_iter().find(|w| w.id() == id)?;
    let (size, _) = layout::frame_size(win, Vec2::new(1920.0, 1080.0), 1.0.into());
    let chrome = match win {
        Win::Escape => RustFrameChrome::Dialog,
        Win::Abilities => RustFrameChrome::DockedPanel,
        Win::Vendor => RustFrameChrome::Standard,
    };
    let mut spec = rust_frame_spec_at(id, win.title(), chrome, size.to_array(), None);
    if win == Win::Vendor {
        spec.anchor = RustFrameAnchor::CenterOffset(-layout::ASIDE, 0.0);
    }
    Some(spec)
}

/// Sizes a window's frame for the stage and gives it its title. The Escape menu
/// has no size bar.
fn fit(rust_frames: &mut RustWindowFrames, win: Win, title: &str, stage: Vec2, wanted: WantedSize) {
    let (size, range) = layout::frame_size(win, stage, wanted);
    if win == Win::Escape {
        rust_frames.set_size(win.id(), size.x, size.y, stage);
    } else {
        rust_frames.fit(win.id(), size, range, stage);
    }
    rust_frames.set_title(win.id(), title);
}

pub(crate) fn is_open(o: &Overlay, win: Win) -> bool {
    o.windows.is_open(win.id())
}

fn set_open_as(o: &mut Overlay, win: Win, open: bool, _title: &str) {
    if is_open(o, win) == open {
        return;
    }
    if open {
        custom_menus::register_builtins(o);
        if win != Win::Escape {
            set_open(o, Win::Escape, false);
        }
    }
    o.windows.toggle(win.id(), &o.thread);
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

/// The rebuilt window that gets the mouse at this point: the highest whose
/// inside is there.
pub(super) fn on_top(
    o: &Overlay,
    rust_frames: &RustWindowFrames,
    stage: Vec2,
    at: Vec2,
) -> Option<&'static str> {
    GAME_KEY_IDS
        .into_iter()
        .filter(|id| match Win::ALL.into_iter().find(|w| w.id() == *id) {
            Some(win) => shows(o, win),
            None => o.windows.is_open(id) && !o.modal_open(),
        })
        .filter(|id| modern_window_covers(rust_frames, stage, id, at.x, at.y))
        .max_by_key(|id| rust_frames.content_z_index(id))
}

/// A place in logical pixels as a part of the screen, as the frames' places
/// are given.
pub(super) fn part_at(window: &Window, at: Vec2) -> Vec2 {
    at / Vec2::new(window.width().max(1.0), window.height().max(1.0))
}

/// The buttons of the Escape menu, from top to bottom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Entry {
    Update,
    Tutorials,
    Preferences,
    Editor,
    Save,
    Load,
    Addons,
    Logout,
    Quit,
}

impl Entry {
    /// What a gamepad's focus knows the button by.
    fn name(self) -> &'static str {
        match self {
            Entry::Update => "update",
            Entry::Tutorials => "tutorials",
            Entry::Preferences => "preferences",
            Entry::Editor => "editor",
            Entry::Save => "save",
            Entry::Load => "load",
            Entry::Addons => "addons",
            Entry::Logout => "logout",
            Entry::Quit => "quit",
        }
    }

    /// What A does there.
    fn label(self) -> &'static str {
        match self {
            Entry::Logout => "Exit to main menu",
            Entry::Quit => "Quit game",
            _ => "Open",
        }
    }
}

const MENU: [(Entry, &str); 9] = [
    (Entry::Update, "LATEST UPDATE"),
    (Entry::Tutorials, "TUTORIALS"),
    (Entry::Preferences, "PREFERENCES"),
    (Entry::Editor, "INTERFACE EDITOR"),
    (Entry::Save, "SAVE GAME"),
    (Entry::Load, "LOAD GAME"),
    (Entry::Addons, "ADDONS"),
    (Entry::Logout, "EXIT TO MAIN MENU"),
    (Entry::Quit, "QUIT GAME"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Page {
    #[default]
    Sale,
    Buyback,
    Repair,
}

impl Page {
    fn name(self) -> &'static str {
        match self {
            Page::Sale => "sale",
            Page::Buyback => "buyback",
            Page::Repair => "repair",
        }
    }

    /// The page to the left (-1) or right (1) of this one. Only a vendor who
    /// repairs has the last one.
    fn beside(self, by: i32, can_repair: bool) -> Option<Page> {
        let to = match (self, by.signum()) {
            (Page::Sale, 1) | (Page::Repair, -1) => Page::Buyback,
            (Page::Buyback, 1) => Page::Repair,
            (Page::Buyback, -1) => Page::Sale,
            _ => return None,
        };
        (to != Page::Repair || can_repair).then_some(to)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Pull {
    Category,
    Filter,
    Sort,
}

impl Pull {
    const ALL: [Pull; 3] = [Pull::Category, Pull::Filter, Pull::Sort];

    fn name(self) -> &'static str {
        match self {
            Pull::Category => "category",
            Pull::Filter => "filter",
            Pull::Sort => "sort",
        }
    }

    /// The window it is in.
    fn win(self) -> Win {
        match self {
            Pull::Category => Win::Abilities,
            Pull::Filter | Pull::Sort => Win::Vendor,
        }
    }

    /// The open list's own name among the windows of the menu focus. It
    /// begins with the name of the window it is in.
    fn window_id(self) -> &'static str {
        match self {
            Pull::Category => "openhero_abilities/category",
            Pull::Filter => "openhero_vendor/filter",
            Pull::Sort => "openhero_vendor/sort",
        }
    }
}

const FILTERS: [&str; 2] = ["Show All", "Affordable"];
const SORTS: [&str; 3] = ["Sort by Name", "Sort by Price", "Sort by Quality"];
/// The Abilities window's groups after the combat style's own.
const OTHER_GROUPS: [&str; 4] = ["General", "Legacy", "Pets", "Mounts"];

/// What a click does, and what the mouse is over.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Act {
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

/// How a part looks with the pointer where it is. `lit` is the part under the
/// pointer, and `held` is the one that a button went down on. While a button is
/// held on one part, no other part lights up.
fn pointer_on(part: Part, lit: Option<Part>, held: Option<Part>) -> PointerState {
    let over = lit == Some(part);
    match held {
        _ if part.1 == Act::Block => PointerState::Up,
        // The bar follows the mouse even beside it.
        Some(held) if held == part && (over || part.1 == Act::Track) => PointerState::Down,
        None if over => PointerState::Over,
        _ => PointerState::Up,
    }
}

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
    /// The part that a mouse button is held on.
    held: Option<Part>,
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

    /// Scrolls a window's list by rows. Answers false when it stays where it
    /// is.
    fn scroll(&mut self, win: Win, by: i64) -> bool {
        let Some((first, last)) = self.first.get_mut(&win) else {
            return false;
        };
        let next = (*first as i64 + by).clamp(0, *last as i64) as usize;
        std::mem::replace(first, next) != next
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
    /// Tells it from the page's other rows. It comes from the item, so it
    /// stays when rows before it go.
    key: String,
    icon: String,
    name: String,
    quality: u32,
    price: u32,
    /// What it costs in other currencies, on top of the credits.
    currencies: Vec<Price>,
    affordable: bool,
}

/// The rows of the open page, filtered and in order.
fn vendor_rows(
    vendor: &VendorSession,
    inventory: &PlayerInventory,
    (credits, purse): (i64, &Purse),
    (page, filter, sort): (Page, usize, usize),
) -> Vec<Row> {
    let row = |act, item: &flash_hud::panels::ItemEntry, price: u32| Row {
        act,
        key: item.id.to_string(),
        icon: item.icon.clone(),
        name: item.name.clone(),
        quality: item.quality,
        price,
        currencies: Vec::new(),
        affordable: credits >= i64::from(price),
    };
    let mut rows: Vec<Row> = match page {
        Page::Sale => vendor
            .offers
            .iter()
            .map(|x| {
                let mut row = row(Act::Offer(x.ui_id), &x.item, x.buy_price);
                row.affordable &= purse.can_pay(&x.currency_prices).is_ok();
                row.currencies.clone_from(&x.currency_prices);
                row
            })
            .collect(),
        Page::Buyback => vendor
            .buyback
            .iter()
            .enumerate()
            .map(|(n, x)| {
                let id = super::vendor::VENDOR_BUYBACK_ID_BASE | n as u32;
                Row {
                    key: vendor.buyback_key(n).unwrap_or_default(),
                    ..row(Act::Buyback(id), &x.item, x.price)
                }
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
        // SWTOR adds up the prices of every currency here.
        1 => rows.sort_by_key(|r| {
            let others = r.currencies.iter().map(|p| u64::from(p.amount));
            u64::from(r.price) + others.sum::<u64>()
        }),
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
    controls: Query<'w, 's, (&'static Part, &'static mut RetailControl)>,
}

/// What the player's hands do this frame.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct Hands<'w, 's> {
    /// The mouse, or the pointer that a gamepad moves.
    hand: MenuHand<'w, 's>,
    keys: Res<'w, ButtonInput<KeyCode>>,
    typed: MessageReader<'w, 's, KeyboardInput>,
    windows: Query<'w, 's, &'static Window, With<PrimaryWindow>>,
}

/// The shared menu focus, as these windows use it.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct Menus<'w, 's> {
    windows: Option<ResMut<'w, MenuWindows>>,
    targets: Option<ResMut<'w, MenuTargets>>,
    focus: Option<ResMut<'w, MenuFocus>>,
    pointer: Option<Res<'w, MenuPointer>>,
    presses: MessageReader<'w, 's, MenuPress>,
    scrolls: MessageReader<'w, 's, MenuScroll>,
}

impl Menus<'_, '_> {
    /// Reports the open pulldown as a window of its own, so that B closes it
    /// first, and takes the closed ones back.
    fn pulled(&mut self, open: Option<Pull>) {
        let Some(windows) = self.windows.as_deref_mut() else {
            return;
        };
        for pull in Pull::ALL {
            if open == Some(pull) {
                windows.open(OpenWindow::new(pull.window_id()).layer(Layer::List));
            } else {
                windows.close(pull.window_id());
            }
        }
    }

    fn go_to(&mut self, key: TargetKey) {
        if let Some(focus) = self.focus.as_deref_mut() {
            focus.go_to(key);
        }
    }

    fn set_traits(&mut self, win: Win, traits: WindowTraits) {
        if let Some(targets) = self.targets.as_deref_mut() {
            targets.set_traits(win.id(), traits);
        }
    }

    /// Whether the pointer is over something above this window that is not
    /// one of the rebuilt windows, such as the list of options. A gamepad's
    /// press also belongs to the window with the focus and to no other.
    fn covers(&self, win: Win, cursor: Option<Vec2>) -> bool {
        let above = self.windows.as_deref().is_some_and(|windows| {
            windows.iter().any(|w| {
                w.layer >= Layer::List
                    && w.id != ids::CONTEXT_MENU
                    && !GAME_KEY_IDS.iter().any(|id| w.id.as_str().starts_with(id))
                    && cursor.zip(w.rect).is_some_and(|(at, r)| r.contains(at))
            })
        });
        let pad = self
            .pointer
            .as_deref()
            .is_some_and(|p| p.is_pad() && p.free().is_none());
        let focused = self.focus.as_deref().and_then(MenuFocus::window);
        above || (pad && focused.is_some_and(|f| !f.as_str().starts_with(win.id())))
    }

    /// Whether the gamepad's focus is on a part of this window.
    fn is_in(&self, win: Win) -> bool {
        let pointer = self.pointer.as_deref();
        let on_target =
            pointer.is_some_and(|p| p.is_pad() && p.free().is_none() && !p.is_carrying());
        let target = self.focus.as_deref().and_then(MenuFocus::target);
        on_target && target.is_some_and(|t| t.window == *win.id())
    }

    /// Whether the on-screen keyboard is up. Its clicks must not end the
    /// typing they are for.
    fn keyboard_open(&self) -> bool {
        let top = self.windows.as_deref().and_then(MenuWindows::top);
        top.is_some_and(|w| w.layer == Layer::Keyboard)
    }

    /// Whether a gamepad carries an icon, and whether B has just put it back.
    fn carry(&self) -> (bool, bool) {
        let pointer = self.pointer.as_deref();
        pointer.map_or((false, false), |p| (p.is_carrying(), p.was_cancelled()))
    }

    /// The slot of the quickbar that has the gamepad's focus, counted from 1.
    fn quickbar_slot(&self) -> Option<u32> {
        self.pointer
            .as_deref()
            .filter(|p| p.is_pad() && p.free().is_none())?;
        let target = self.focus.as_deref()?.target()?;
        if target.window != "quickbar" {
            return None;
        }
        target.id.as_str().strip_prefix("bar/")?.parse().ok()
    }
}

/// What the windows read and do not change.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct Facts<'w> {
    feed: Res<'w, Feed>,
    inventory: Res<'w, PlayerInventory>,
    purse: Res<'w, Purse>,
    taxis: Option<Res<'w, crate::taxi::Taxis>>,
    install: Option<Res<'w, viewer::SharedInstall>>,
    ui_scale: Res<'w, UiScale>,
    font: Option<Res<'w, super::GameUiFont>>,
    bold: Option<Res<'w, super::render::GameUiFontBold>>,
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
    mut menus: Menus,
    mut rust_frames: ResMut<RustWindowFrames>,
    mut last_hot: Local<Option<Act>>,
) {
    let Some(mut overlay) = overlay else {
        menus.pulled(None);
        return;
    };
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
        menus.presses.clear();
        menus.scrolls.clear();
        menus.pulled(None);
        if state.drag.take().is_some() {
            send(o, "cmdDragIconClear", vec![]);
        }
        (state.pressed, state.tracking, state.typing) = (None, None, false);
        state.held = None;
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
        state.sprites = Some(viewer_hud::uiart::sprites(
            sheet_ui::small_pictures(&install.0),
            &mut images,
        ));
    }

    // --- Where the windows are ---
    let ui = facts.ui_scale.0.max(0.1);
    let logical = Vec2::new(window.width(), window.height()) / ui;
    let mut scales: HashMap<Win, f32> = HashMap::new();
    let stage = Vec2::new(window.width().max(1.0), window.height().max(1.0));
    for win in Win::ALL {
        if !is_open(o, win) {
            continue;
        }
        let title = if win == Win::Vendor && !vendor.vendor_name.is_empty() {
            vendor.vendor_name.as_str()
        } else {
            win.title()
        };
        fit(
            &mut rust_frames,
            win,
            title,
            stage,
            game.menu.window_size(win.id()),
        );
        // The focus would go back to the last entry, which may be Quit Game.
        if win == Win::Escape && !state.roots.contains_key(&win) {
            menus.go_to(targets::escape_start());
        }
        let root = state
            .roots
            .entry(win)
            .or_insert_with(|| (draw::spawn_root(&mut commands, win), 0))
            .0;
        let place = shows(o, win)
            .then(|| modern_window_dock_frac(&rust_frames, stage, win.id()))
            .flatten();
        let Ok((mut node, mut shown, mut z)) = nodes.roots.get_mut(root) else {
            continue;
        };
        let Some(place) = place else {
            shown.set_if_neq(Visibility::Hidden);
            continue;
        };
        let [left, top, right, bottom] = layout::inside(win, place, stage);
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
        z.set_if_neq(GlobalZIndex(rust_frames.content_z_index(win.id())));
        let inside = logical * Vec2::new(right - left, bottom - top);
        let scale = (inside / layout::design(win)).min_element().max(0.2);
        scales.insert(win, super::window_frame::steady(scale));
    }

    // --- What the player does ---
    let cursor = hands.hand.cursor_physical();
    let part = hands.hand.cursor_logical().map(|at| part_at(window, at));
    let mut top = part.and_then(|at| on_top(o, &rust_frames, stage, at));
    if let Some(win) = Win::ALL.into_iter().find(|w| menus.is_in(*w))
        && top.is_some_and(|id| id != win.id())
    {
        // The focus went to a part that another window hides.
        o.windows.set_focused(win.id(), true);
        rust_frames.bring_to_front(win.id());
        top = part.and_then(|at| on_top(o, &rust_frames, stage, at));
    }
    let hovered = nodes
        .parts
        .iter()
        .filter(|(_, _, _, _, p)| top == Some(p.0.id()) && scales.contains_key(&p.0))
        .filter(|(_, node, at, _, _)| cursor.is_some_and(|c| node.contains_point(**at, c)))
        .max_by_key(|(_, _, _, stack, _)| stack.0)
        .map(|(entity, _, _, _, part)| (entity, *part))
        .filter(|(_, part)| !menus.covers(part.0, cursor));
    let hot = hovered.map(|h| h.1.1);
    if hot.is_some() && hot != *last_hot && !matches!(hot, Some(Act::Block)) {
        crate::ui_sound::request("play_gui_interface_rollover");
    }
    *last_hot = hot;
    let left = MouseButton::Left;
    if !hands.hand.pressed(left) && !hands.hand.pressed(MouseButton::Right) {
        state.held = None;
    }
    if hands.hand.just_pressed(left) && !menus.keyboard_open() {
        state.typing = hot == Some(Act::Search);
        if !matches!(hot, Some(Act::Open(_) | Act::Pick(..))) {
            state.pull = None;
        }
        if let (Some((_, Part(win, act))), Some(at)) = (hovered, cursor) {
            o.windows.set_focused(win.id(), true);
            rust_frames.bring_to_front(win.id());
            state.held = Some(Part(win, act));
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
    if hands.hand.just_pressed(MouseButton::Right)
        && state.drag.is_none()
        && let Some((_, part)) = hovered
    {
        let act = part.1;
        // A right click does something on a row and nowhere else.
        if is_row(act) {
            state.held = Some(part);
        }
        let alt = hands
            .keys
            .any_pressed([KeyCode::AltLeft, KeyCode::AltRight]);
        use_row(act, alt, o);
    }
    // An icon comes along once the mouse has moved. With a gamepad it also
    // does where the D-pad leads nowhere, so that letting go is no click.
    let (carrying, cancelled) = menus.carry();
    if let (Some((drag, from)), Some(at)) = (&state.pressed, cursor)
        && state.drag.is_none()
        && (carrying || from.distance(at) > DRAG_START)
    {
        let drag = drag.clone();
        begin_drag(drag.act, o, &vendor);
        state.drag = Some(drag);
    }
    if !hands.hand.pressed(left) {
        state.tracking = None;
        let pressed = state.pressed.take();
        if let Some(drag) = state.drag.take() {
            // After B, the bag may still name the slot of the frame before.
            let end = if cancelled {
                Drop::Nowhere
            } else {
                let over_hud = top.is_none() && o.thread.cursor_over();
                dropped(drag.act, sheet.bag_slot, menus.quickbar_slot(), over_hud)
            };
            match end {
                Drop::Quickbar(slot) => send(
                    o,
                    "cmdDragIconEnd",
                    vec![number(slot), number(con::CON_DRAGGER_QUICKBAR)],
                ),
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
            && !cancelled
        {
            use_row(act, false, o);
        }
    }
    o.panel_drag = state.drag.is_some();
    // A dragged icon lights nothing in the window.
    let (lit, held) = if state.drag.is_some() {
        (None, None)
    } else {
        (hovered.map(|h| h.1), state.held)
    };
    for (part, mut control) in &mut nodes.controls {
        let now = Some(pointer_on(*part, lit, held));
        if control.pointer != now {
            control.pointer = now;
        }
    }
    let wheel = hands.hand.scroll().delta.y;
    if let Some((_, Part(win, _))) = hovered
        && wheel != 0.0
    {
        state.scroll(win, -wheel.signum() as i64);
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
    // What a gamepad asks for beside its clicks.
    let mut end_of_list = None;
    for press in menus.presses.read() {
        let pull = Pull::ALL.into_iter().find(|p| press.is_for(p.window_id()));
        if let Some(pull) = pull {
            if press.act == MenuAct::Close && state.pull == Some(pull) {
                click(Act::Open(pull), state, o, &mut game);
            }
            continue;
        }
        let Some(win) = Win::ALL.into_iter().find(|w| press.is_for(w.id())) else {
            continue;
        };
        match press.act {
            MenuAct::LeaveText => state.typing = false,
            MenuAct::Tab(by) if win == Win::Vendor => {
                if let Some(page) = state.page.beside(by, vendor.can_repair) {
                    click(Act::Page(page), state, o, &mut game);
                }
            }
            MenuAct::Page(by) => {
                if !state.scroll(win, i64::from(by) * win.rows() as i64) {
                    end_of_list = Some((win, by > 0));
                }
            }
            // The bar for the window's own size answers for itself.
            MenuAct::Adjust(dir) if press.target == Some(targets::TRACK.into()) => {
                state.scroll(win, i64::from(dir.sign()));
            }
            _ => {}
        }
    }
    for scroll in menus.scrolls.read() {
        if let ScrollBy::Row { dir, .. } = &scroll.by
            && let Some(win) = Win::ALL.into_iter().find(|w| scroll.window == *w.id())
        {
            state.scroll(win, i64::from(dir.sign()));
        }
    }
    menus.pulled(state.pull.filter(|p| shows(o, p.win())));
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
        (credits, &facts.purse),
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
    // LT and RT at the end of a list go to its first or last row.
    if let Some((win, last)) = end_of_list
        && let Some(id) = end_row(win, last, state.page, &rows, &abilities)
    {
        menus.go_to(TargetKey {
            window: win.id().into(),
            id,
        });
    }
    if scales.contains_key(&Win::Vendor) {
        let traits = WindowTraits {
            page: Some(state.page.name().into()),
            has_tabs: true,
            has_pages: rows.len() > layout::VENDOR_ROWS,
            ..default()
        };
        menus.set_traits(Win::Vendor, traits);
    }
    if scales.contains_key(&Win::Abilities) {
        // The other groups do nothing yet, so LB and RB have none to open.
        let traits = WindowTraits {
            has_pages: abilities.len() > layout::ABILITY_ROWS,
            ..default()
        };
        menus.set_traits(Win::Abilities, traits);
    }
    let paint = |scale| Paint {
        scale,
        font: facts.font.as_deref().and_then(|f| f.0.clone()),
        bold: facts.bold.as_deref().and_then(|f| f.0.clone()),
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
            lit,
            held,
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
    let tip = (state.drag.is_none() && !hands.hand.pressed(left))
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

/// The first or the last row of a window's list.
fn end_row(
    win: Win,
    last: bool,
    page: Page,
    rows: &[Row],
    abilities: &[&Slot],
) -> Option<TargetId> {
    fn end<T>(list: &[T], last: bool) -> Option<&T> {
        if last { list.last() } else { list.first() }
    }
    match win {
        Win::Escape => None,
        Win::Abilities => end(abilities, last).map(|s| targets::ability_id(s)),
        Win::Vendor => end(rows, last).map(|r| targets::row_id(page, r)),
    }
}

/// Where a dragged icon was let go.
#[derive(Debug, PartialEq)]
enum Drop {
    Bag(u32),
    /// A slot of the quickbar that a gamepad stands on.
    Quickbar(u32),
    Hud,
    Nowhere,
}

/// What a drop does. On the windows themselves, and so on the place where the
/// drag began, it does nothing.
fn dropped(act: Act, bag_slot: Option<u32>, bar_slot: Option<u32>, over_hud: bool) -> Drop {
    match (act, bag_slot, bar_slot) {
        (Act::Offer(_) | Act::Buyback(_), Some(slot), _) => Drop::Bag(slot),
        (Act::Ability(_), _, Some(slot)) => Drop::Quickbar(slot),
        (Act::Ability(_), _, None) if over_hud => Drop::Hud,
        _ => Drop::Nowhere,
    }
}

fn is_row(act: Act) -> bool {
    matches!(
        act,
        Act::Ability(_) | Act::Offer(_) | Act::Buyback(_) | Act::Repair(_)
    )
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
    match act {
        Act::Page(_) => crate::ui_sound::request("play_gui_interface_windowtab"),
        Act::Open(pull) => crate::ui_sound::request(if state.pull == Some(pull) {
            "play_gui_interface_dropdown_deactivate"
        } else {
            "play_gui_interface_dropdown"
        }),
        Act::Pick(..) => crate::ui_sound::request("play_gui_interface_dropdown_deactivate"),
        Act::RepairAll | Act::Repair(_) => {
            crate::ui_sound::request("play_gui_interface_repairitems")
        }
        Act::Menu(_) | Act::SellJunk => {
            crate::ui_sound::request("play_gui_interface_buttonclick")
        }
        _ => {}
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
        Entry::Preferences => super::preferences_ui::open(o, game),
        Entry::Editor => {
            o.layout_editor_open = true;
            // Before it reads which elements are on.
            super::tactical_layout::sync(o);
            o.thread
                .invoke("asInvokeOnToggleEditMode", vec![Value::Bool(true)]);
        }
        Entry::Save => send(o, "cmdOpenHeroSaveMenu", save("save")),
        Entry::Load => send(o, "cmdOpenHeroSaveMenu", save("load")),
        Entry::Addons => super::preferences_ui::open_addons(o, game),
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
