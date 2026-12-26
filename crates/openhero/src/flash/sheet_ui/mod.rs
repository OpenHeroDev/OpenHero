//! The character sheet and the inventory window, in Bevy UI inside SWTOR's
//! own window frame, as the wardrobe is ([`super::docks`]).
//!
//! The windows show the state SWTOR's movies would be sent, and what the
//! player does goes out as the commands those movies send
//! ([`Overlay::local_commands`]), so both kinds of window have one set of
//! rules (`commands::drain_hud_commands`).

pub(super) mod data;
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
use flash_hud::custom_menu::{CustomMenuState, MenuAnchor, MenuSpec, WindowChrome};
use flash_hud::hsl_enums as con;

use super::docks::{modern_window_covers, modern_window_dock_frac, modern_window_shell_spec_at};
use super::inventory_ui::PlayerInventory;
use super::kit::{self, Paint, Tip};
use super::outfitter::Outfits;
use super::{Feed, Overlay, game_windows, ui_theme};
use crate::portrait::VirtualRoomState;
use data::{Styles, StylesKey};
pub(crate) use layout::STRIP_INSETS;

/// The frames' custom menu ids.
pub(crate) const CHARACTER_ID: &str = "openhero_character";
pub(crate) const INVENTORY_ID: &str = "openhero_inventory";
pub(crate) const IDS: [&str; 2] = [CHARACTER_ID, INVENTORY_ID];

/// The small pictures cut from SWTOR's atlases.
pub(super) const SPRITES: &str = include_str!("../../../../../data/ui/sheet_icons.txt");

/// How far the mouse goes with the button held before an icon comes along,
/// in physical pixels.
const DRAG_START: f32 = 6.0;
/// How long the HUD has to take an icon dropped on it.
const HUD_DROP_WAIT: Duration = Duration::from_millis(400);
/// A held preview button acts again after the first and then each second span.
const HOLD_WAIT: Duration = Duration::from_millis(200);
const HOLD_EVERY: Duration = Duration::from_millis(40);
const LONGEST_TEXT: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Which {
    #[default]
    Character,
    Inventory,
}

impl Which {
    fn id(self) -> &'static str {
        match self {
            Which::Character => CHARACTER_ID,
            Which::Inventory => INVENTORY_ID,
        }
    }

    fn other(self) -> Self {
        match self {
            Which::Character => Which::Inventory,
            Which::Inventory => Which::Character,
        }
    }
}

/// The frame of one of the two windows, sized for a 1080p stage until it
/// opens ([`fit`]).
pub(crate) fn shell_spec(id: &str, saved_position: Option<[f32; 2]>) -> Option<MenuSpec> {
    let (title, character) = match id {
        // SWTOR's has no title: its tabs stand in the header.
        CHARACTER_ID => ("", true),
        INVENTORY_ID => ("INVENTORY", false),
        _ => return None,
    };
    let size = layout::frame_size(character, Vec2::new(1920.0, 1080.0));
    let mut spec = modern_window_shell_spec_at(id, title, size.to_array(), saved_position);
    if character {
        spec.chrome = WindowChrome::ModernWindow;
    }
    Some(spec)
}

/// The HUD stage's size in its own units.
pub(super) fn stage(o: &Overlay) -> Vec2 {
    let scale = o.scale_factor.max(0.1) as f32;
    Vec2::new(o.frame_size.0.max(1) as f32, o.frame_size.1.max(1) as f32) / scale
}

/// Sizes a window's frame for the stage and keeps it on the stage. A frame
/// that changed is built again as it opens.
fn fit(o: &mut Overlay, which: Which) {
    let stage = stage(o);
    let size = layout::frame_size(which == Which::Character, stage);
    let Some(spec) = o.windows.custom_spec_mut(which.id()) else {
        return;
    };
    let mut anchor = spec.anchor;
    if anchor.alignment == MenuAnchor::top_left(0.0, 0.0).alignment {
        let room = (stage - size).max(Vec2::ZERO);
        anchor = MenuAnchor::top_left(anchor.x.clamp(0.0, room.x), anchor.y.clamp(0.0, room.y));
    }
    if spec.size == size.to_array() && spec.anchor.x == anchor.x && spec.anchor.y == anchor.y {
        return;
    }
    spec.size = size.to_array();
    spec.anchor = anchor;
    o.windows
        .set_custom_state(which.id(), CustomMenuState::Registered);
}

fn is_open(o: &Overlay, which: Which) -> bool {
    match which {
        Which::Character => o.char_sheet_open,
        Which::Inventory => o.inventory_open,
    }
}

/// Opens or closes a window. The two never show together, as SWTOR's do not,
/// and the wardrobe closes for the character sheet: both show the preview.
pub(super) fn set_open(o: &mut Overlay, which: Which, open: bool) {
    if is_open(o, which) == open {
        return;
    }
    if open {
        set_open(o, which.other(), false);
        let wardrobe = super::wardrobe_ui::WARDROBE_ID;
        if which == Which::Character && o.windows.is_open(wardrobe) {
            super::custom_menus::toggle_builtin_menu(o, wardrobe);
        }
        super::custom_menus::register_builtins(o);
        fit(o, which);
    }
    if o.windows.is_open(which.id()) != open {
        super::custom_menus::toggle_builtin_menu(o, which.id());
    }
    match which {
        Which::Character => o.char_sheet_open = open,
        Which::Inventory => o.inventory_open = open,
    }
}

pub(super) fn toggle(o: &mut Overlay, which: Which) {
    let open = !is_open(o, which);
    set_open(o, which, open);
}

/// Opens the character sheet at its COMBAT STYLE tab, or closes the sheet.
pub(super) fn toggle_styles(o: &mut Overlay) {
    toggle(o, Which::Character);
    o.sheet_styles_wanted = o.char_sheet_open;
}

/// Whether one of the windows' insides covers this point (screen fractions).
pub(super) fn covers(o: &Overlay, x: f32, y: f32) -> bool {
    IDS.iter()
        .any(|id| o.windows.is_open(id) && modern_window_covers(o, id, x, y) && !drags(o, id, x, y))
}

/// Whether this point is in the strip of the character sheet past its tabs,
/// where the mouse moves the window.
fn drags(o: &Overlay, id: &str, x: f32, y: f32) -> bool {
    id == CHARACTER_ID
        && modern_window_dock_frac(o, id).is_some_and(|[left, top, right, _]| {
            y < top + layout::STRIP / stage(o).y
                && x > left + (right - left) * layout::TABS_END / layout::BODY.x
        })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Tab {
    #[default]
    Gear,
    Outfitter,
    Styles,
    Loadouts,
    Companion,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Side {
    #[default]
    Bag,
    Missions,
    Currency,
}

/// What the keyboard writes into.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Typing {
    #[default]
    Nothing,
    Search,
    Outfit(u32),
    Loadout(u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum List {
    Bag,
    Missions,
    Currency,
    Outfits,
    Abilities,
    Details,
}

/// What a click does, and what the mouse is over.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
enum Action {
    /// Takes the mouse and does nothing.
    Block,
    Tab(Tab),
    Side(Side),
    /// The right panel of COMBAT STYLE: the abilities instead of the tree.
    AbilityList(bool),
    SortMenu,
    Sort(u32),
    Details,
    /// One of the numbers on the left: 0 damage, 1 survivability, 2 support,
    /// 3 item rating.
    Number(u8),
    Alignment,
    Preview,
    Zoom(f32),
    Turn(f32),
    Weapon,
    ResetView,
    Helmet,
    Gear(u8),
    Bag(u32),
    Mission(u32),
    OutfitSlot(u8),
    Outfit(u32),
    OutfitStar(u32),
    OutfitName(u32),
    OutfitCopy(u32),
    AddOutfit,
    ShowGear,
    Unify,
    Corruption,
    Apply,
    Discard,
    Style(u64),
    Discipline(u64),
    Choice {
        id: u64,
        level: i64,
    },
    TreeAbility(u64),
    Ability(u32),
    Search,
    Loadout(u8),
    LoadoutName(u8),
    LoadoutCopy(u8),
    NewLoadout,
    Role(u8),
    /// The bar beside a list.
    Track(List),
    /// SWTOR has this button and OpenHero nothing behind it yet.
    Missing(&'static str),
}

/// A list the wheel turns, and its last first row.
#[derive(Component, Clone, Copy)]
struct Wheel(List, usize);

/// The border a node has while the mouse is elsewhere.
#[derive(Component, Clone, Copy)]
struct Edge(Color);

#[derive(Component)]
pub(crate) struct SheetRoot;

/// The tooltip, and the icon a drag carries.
#[derive(Component)]
pub(crate) struct Floating;

#[derive(Debug, Clone, PartialEq)]
struct Drag {
    /// What is dragged: the id and SWTOR's name for where it came from.
    id: u32,
    from: u32,
    icon: String,
}

#[derive(Resource, Default)]
pub(crate) struct SheetState {
    root: Option<Entity>,
    which: Which,
    tab: Tab,
    side: Side,
    ability_list: bool,
    sort_menu: bool,
    details: bool,
    first: HashMap<List, usize>,
    typing: Typing,
    text: String,
    search: String,
    turning: Option<Vec2>,
    tracking: Option<List>,
    held: Option<(Action, Instant)>,
    /// Where the button went down on an icon.
    pressed: Option<(Drag, Vec2)>,
    drag: Option<Drag>,
    dropped_on_hud: Option<Instant>,
    /// The bag slot under the mouse, for a drag that began in another window.
    pub(super) bag_slot: Option<u32>,
    /// The preview has been asked for at this window's size.
    preview: bool,
    /// The loadout picked in the list.
    loadout: u8,
    icons: HashMap<String, Option<Handle<Image>>>,
    sprites: Option<HashMap<&'static str, Handle<Image>>>,
    styles: Option<(StylesKey, Styles)>,
    reading: Option<(StylesKey, bevy::tasks::Task<Option<Styles>>)>,
    drawn: u64,
    tip: Option<(Tip, Entity)>,
    ghost: Option<Entity>,
}

impl SheetState {
    fn first(&self, list: List) -> usize {
        self.first.get(&list).copied().unwrap_or(0)
    }

    fn styles(&self) -> Option<&Styles> {
        self.styles.as_ref().map(|(_, s)| s)
    }

    /// Lets the HUD's own dragger drop its icon on what is under the mouse.
    pub(super) fn drop_on_hud(&mut self, o: &Overlay) {
        o.thread
            .call("as.Dragger", "onConversionIconButtonReleaseOutside", vec![]);
        self.dropped_on_hud = Some(Instant::now());
    }

    /// Lets go of what the mouse and the keyboard hold.
    fn let_go(&mut self, commands: &mut Commands, o: &mut Overlay) {
        self.typing = Typing::Nothing;
        self.turning = None;
        self.tracking = None;
        self.held = None;
        self.pressed = None;
        if self.drag.take().is_some() {
            send(o, "cmdDragIconClear", vec![]);
        }
        for entity in [self.ghost.take(), self.tip.take().map(|t| t.1)]
            .into_iter()
            .flatten()
        {
            commands.entity(entity).despawn();
        }
        o.sheet_typing = false;
        o.sheet_drag = false;
    }
}

/// Sends a command as SWTOR's movies do.
fn send(o: &mut Overlay, name: &str, args: Vec<Value>) {
    o.local_commands.push((name.to_string(), args));
}

fn number(n: impl Into<f64>) -> Value {
    Value::Number(n.into())
}

/// A record's id as the commands carry it: the game rounds its own ids the
/// same way to find it again.
fn id_value(id: u64) -> Value {
    Value::Number(id as f64)
}

/// The window's own nodes.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct Nodes<'w, 's> {
    root: Query<
        'w,
        's,
        (
            &'static mut Node,
            &'static mut Visibility,
            &'static mut GlobalZIndex,
        ),
        (With<SheetRoot>, Without<Floating>),
    >,
    floating: Query<'w, 's, &'static mut Node, (With<Floating>, Without<SheetRoot>)>,
    actions: Query<
        'w,
        's,
        (
            Entity,
            &'static ComputedNode,
            &'static UiGlobalTransform,
            &'static ComputedStackIndex,
            &'static Action,
        ),
    >,
    wheels: Query<
        'w,
        's,
        (
            &'static ComputedNode,
            &'static UiGlobalTransform,
            &'static Wheel,
        ),
    >,
    edges: Query<'w, 's, (Entity, &'static Edge, &'static mut BorderColor)>,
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

/// What the window reads and does not change.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct Facts<'w> {
    feed: Res<'w, Feed>,
    taxis: Option<Res<'w, crate::taxi::Taxis>>,
    install: Option<Res<'w, viewer::SharedInstall>>,
    catalog: Option<Res<'w, viewer::SharedCatalog>>,
    ui_scale: Res<'w, UiScale>,
    font: Option<Res<'w, super::GameUiFont>>,
    bold: Option<Res<'w, super::render::GameUiFontBold>>,
    widgets: Option<Res<'w, super::ui_theme::SwtorWidgetHandles>>,
}

/// Runs the open window: does what is clicked, dragged and typed, and draws
/// it again when what it shows has changed.
#[allow(clippy::too_many_arguments)]
pub(super) fn update(
    mut commands: Commands,
    overlay: Option<ResMut<Overlay>>,
    mut game: ResMut<crate::Game>,
    mut state: ResMut<SheetState>,
    outfits: Res<Outfits>,
    inventory: Res<PlayerInventory>,
    mut room: Option<ResMut<VirtualRoomState>>,
    mut images: ResMut<Assets<Image>>,
    facts: Facts,
    mut nodes: Nodes,
    mut hands: Hands,
) {
    let Some(mut overlay) = overlay else { return };
    let o = &mut *overlay;
    let state = &mut *state;
    // The frame's close button and Escape close it without `set_open`.
    o.char_sheet_open = o.windows.is_open(CHARACTER_ID);
    o.inventory_open = o.windows.is_open(INVENTORY_ID);
    if (o.char_sheet_open || o.inventory_open)
        && (!o.shown
            || game.talk.is_some()
            || game.creating
            || crate::ccs::active()
            || crate::charselect::active())
    {
        set_open(o, Which::Character, false);
        set_open(o, Which::Inventory, false);
    }
    // The HUD had its time to take an icon dropped on it.
    if state
        .dropped_on_hud
        .is_some_and(|at| at.elapsed() >= HUD_DROP_WAIT)
    {
        state.dropped_on_hud = None;
        if o.drag_source.is_some() {
            send(o, "cmdDragIconClear", vec![]);
        }
    }
    let which = if o.char_sheet_open {
        Which::Character
    } else {
        Which::Inventory
    };
    let open = o.char_sheet_open || o.inventory_open;
    if state.root.is_some() && (!open || which != state.which) {
        state.let_go(&mut commands, o);
        if let Some(root) = state.root.take() {
            commands.entity(root).despawn();
        }
        // The wardrobe, if it opened, asks for the preview at its own size.
        if state.which == Which::Character
            && let Some(room) = room.as_deref_mut()
        {
            room.deactivate();
            if std::mem::take(&mut room.weapon_drawn) {
                game.holster = true;
            }
        }
        state.preview = false;
        state.icons.clear();
        state.sort_menu = false;
        state.details = false;
        state.search.clear();
        state.first.clear();
        state.bag_slot = None;
    }
    if !open {
        hands.typed.clear();
        return;
    }
    let (Some(install), Ok(window)) = (facts.install.as_deref(), hands.windows.single()) else {
        return;
    };
    let opened = state.root.is_none();
    let root = *state
        .root
        .get_or_insert_with(|| draw::spawn_root(&mut commands));
    if opened {
        state.which = which;
        state.drawn = 0;
        state.tab = Tab::Gear;
        state.side = Side::Bag;
    }
    if std::mem::take(&mut o.sheet_styles_wanted) {
        state.tab = Tab::Styles;
    }
    if state.sprites.is_none() {
        state.sprites = Some(viewer_hud::uiart::load_sprites(
            &install.0,
            SPRITES,
            &mut images,
        ));
    }

    // Hidden under the Escape menu and dialogs, and until the frame is up.
    let dock = (!o.modal_open())
        .then(|| modern_window_dock_frac(o, which.id()))
        .flatten();
    let Some(place) = dock else {
        if let Ok((_, mut shown, _)) = nodes.root.get_mut(root) {
            shown.set_if_neq(Visibility::Hidden);
        }
        state.let_go(&mut commands, o);
        hands.typed.clear();
        return;
    };
    if let Ok((mut node, mut shown, mut z)) = nodes.root.get_mut(root) {
        let want = Node {
            left: Val::Percent(place[0] * 100.0),
            top: Val::Percent(place[1] * 100.0),
            width: Val::Percent((place[2] - place[0]).max(0.001) * 100.0),
            height: Val::Percent((place[3] - place[1]).max(0.001) * 100.0),
            ..node.clone()
        };
        node.set_if_neq(want);
        shown.set_if_neq(Visibility::Visible);
        z.set_if_neq(GlobalZIndex(game_windows::height(o, which.id())));
    }

    let ui = facts.ui_scale.0.max(0.1);
    let logical = Vec2::new(window.width(), window.height()) / ui;
    let inside = logical * Vec2::new(place[2] - place[0], place[3] - place[1]);
    let design = layout::design(which == Which::Character);
    let strip = if which == Which::Character {
        layout::STRIP / ui
    } else {
        0.0
    };
    let scale = ((inside - Vec2::new(0.0, strip)) / design)
        .min_element()
        .max(0.2);

    // Asked for once the frame is up, a frame or more after the window opened.
    if which == Which::Character
        && !state.preview
        && let Some(room) = room.as_deref_mut()
    {
        let pixels = scale * ui * window.scale_factor();
        room.activate(
            "rtt_csheet_pc",
            Some((layout::PREVIEW[2] * pixels, layout::PREVIEW[3] * pixels)),
            1.0,
        );
        state.preview = true;
    }

    // --- What the player does ---
    let cursor = window.physical_cursor_position();
    let over = |node: &ComputedNode, at: &UiGlobalTransform| {
        cursor.is_some_and(|c| node.contains_point(*at, c))
    };
    // The window on top there, of those that are not Flash.
    let top = game_windows::cursor_part(window).and_then(|at| game_windows::on_top(o, at));
    let hovered = nodes
        .actions
        .iter()
        .filter(|(_, node, at, _, _)| top == Some(which.id()) && over(node, at))
        .max_by_key(|(_, _, _, stack, _)| stack.0)
        .map(|(entity, _, _, _, action)| (entity, *action));
    let hot = hovered.map(|h| h.1);
    state.bag_slot = match hot {
        Some(Action::Bag(slot)) => Some(slot),
        _ => None,
    };
    for (entity, edge, mut border) in &mut nodes.edges {
        let lit = hovered.is_some_and(|h| h.0 == entity) && state.drag.is_none();
        border.set_if_neq(BorderColor::all(if lit {
            ui_theme::BORDER_HOVER
        } else {
            edge.0
        }));
    }

    let left = MouseButton::Left;
    if hands.mouse.just_pressed(left) {
        let named = hot.is_some_and(|a| {
            matches!(
                a,
                Action::Search | Action::OutfitName(_) | Action::LoadoutName(_)
            )
        });
        if !named && state.typing != Typing::Nothing {
            state.typing = Typing::Nothing;
        }
        if !matches!(hot, Some(Action::SortMenu | Action::Sort(_))) {
            state.sort_menu = false;
        }
        if let (Some(action), Some(at)) = (hot, cursor) {
            o.windows.set_focused(which.id(), true);
            state.pressed = draggable(action, o, &inventory, &facts.feed).map(|d| (d, at));
            match action {
                Action::Preview => state.turning = Some(at),
                Action::Track(list) => state.tracking = Some(list),
                Action::Zoom(_) | Action::Turn(_) => {
                    state.held = Some((action, Instant::now() + HOLD_WAIT));
                }
                _ => {}
            }
            act(
                action,
                state,
                o,
                &mut game,
                &outfits,
                &inventory,
                room.as_deref_mut(),
            );
        }
    }
    if hands.mouse.just_pressed(MouseButton::Right)
        && state.drag.is_none()
        && let Some(action) = hot
    {
        let alt = hands
            .keys
            .any_pressed([KeyCode::AltLeft, KeyCode::AltRight]);
        let item = match action {
            Action::Bag(slot) => bag_item(&inventory, slot).map(|i| i.id),
            Action::Gear(slot) => inventory.equipped[usize::from(slot) - 1]
                .as_ref()
                .map(|i| i.id),
            _ => None,
        };
        if let Some(id) = item {
            send(
                o,
                "cmdUseItem",
                vec![number(id), Value::Bool(false), Value::Bool(alt)],
            );
        } else if let Action::OutfitSlot(slot) = action {
            send(o, "cmdRemoveStamp", vec![number(slot)]);
        }
    }

    // An icon comes along once the mouse has moved.
    if let (Some((drag, from)), Some(at)) = (&state.pressed, cursor)
        && state.drag.is_none()
        && from.distance(at) > DRAG_START
    {
        let drag = drag.clone();
        send(
            o,
            "cmdDragIconBegin",
            vec![number(drag.id), number(drag.from)],
        );
        state.drag = Some(drag);
    }
    if !hands.mouse.pressed(left) {
        state.pressed = None;
        state.turning = None;
        state.tracking = None;
        state.held = None;
        if let Some(drag) = state.drag.take() {
            drop_icon(&drag, hot, top, state, o);
        }
    }
    o.sheet_drag = state.drag.is_some() || state.turning.is_some();

    if let Some(room) = room.as_deref_mut() {
        if let (Some(from), Some(to)) = (state.turning, cursor)
            && from != to
        {
            room.drag(to.x - from.x, from.y - to.y);
            state.turning = Some(to);
        }
        if let Some((action, next)) = state.held
            && Instant::now() >= next
        {
            view_by(action, room);
            state.held = Some((action, Instant::now() + HOLD_EVERY));
        }
    }
    let notches = hands.wheel.delta.y;
    if notches != 0.0 {
        let list = nodes.wheels.iter().find(|(n, at, _)| over(n, at));
        if let Some((_, _, Wheel(list, last))) = list {
            let now = state.first(*list) as f32 - notches.signum();
            state
                .first
                .insert(*list, now.clamp(0.0, *last as f32) as usize);
        } else if hot == Some(Action::Preview)
            && let Some(room) = room.as_deref_mut()
        {
            room.scroll_zoom(notches.signum());
        }
    }
    if let (Some(list), Some(at)) = (state.tracking, cursor)
        && let Some((_, node, place, _, _)) = nodes
            .actions
            .iter()
            .find(|(.., a)| **a == Action::Track(list))
        && let Some((_, _, Wheel(_, last))) = nodes.wheels.iter().find(|(_, _, w)| w.0 == list)
        && let Some(p) = node.normalize_point(*place, at)
    {
        let first = ((p.y + 0.5).clamp(0.0, 1.0) * *last as f32).round() as usize;
        state.first.insert(list, first);
    }
    write(state, o, hands.typed.read());
    o.sheet_typing = state.typing != Typing::Nothing;

    // --- What it shows ---
    if which == Which::Character {
        read_styles(state, &game, install, facts.catalog.as_deref());
    }
    let level = u32::from(game.player_level.max(1));
    let chosen = game.menu.gameplay.chosen();
    let loadouts = crate::charselect::current_loadout_state(
        game.menu.gameplay.loadout,
        game.menu.gameplay.discipline,
        game.menu.gameplay.utilities,
    );
    if state.loadout == 0 {
        state.loadout = loadouts.active_loadout;
    }
    let origin = crate::charselect::origin_key().unwrap_or(game.menu.gameplay.loadout_key());
    let companion = o.thread.companion_state();
    if state.tab == Tab::Companion && !companion.active {
        state.tab = Tab::Gear;
    }
    let standing = facts.catalog.as_deref().map(|catalog| {
        let (light, dark) = game.world.quests.alignment();
        let tiers = super::alignment::tiers(&install.0, &catalog.0);
        (tiers.standing(light, dark), light, dark)
    });
    let view = draw::View {
        state,
        sheet: &o.last_char_sheet,
        inputs: o.sheet_inputs.as_ref(),
        money: &o.currencies,
        mission_items: &o.mission_items,
        inventory: &inventory,
        outfits: &outfits,
        bar: &facts.feed.bar,
        room: room.as_deref(),
        credits: facts
            .taxis
            .as_deref()
            .map_or(0, crate::taxi::Taxis::credits),
        cost: outfits.pending_cost(level),
        level,
        name: facts.feed.player.as_ref().map_or("", |p| p.name.as_str()),
        style: chosen.advanced_name,
        discipline: chosen.name,
        class: crate::charselect::origin_label().unwrap_or(chosen.advanced_name),
        force: super::discipline::is_force_origin(origin),
        empire: matches!(
            origin,
            "sith_warrior"
                | "sith_inquisitor"
                | "sith_sorcerer"
                | "bounty_hunter"
                | "agent"
                | "imperial_agent"
                | "spy"
        ),
        standing,
        loadouts,
        companion,
        paint: Paint {
            scale,
            left: if which == Which::Character {
                0.0
            } else {
                layout::SIDE_LEFT
            },
            top: strip / scale,
            font: facts.font.as_deref().and_then(|f| f.0.clone()),
            bold: facts.bold.as_deref().and_then(|f| f.0.clone()),
            widgets: facts.widgets.as_deref().cloned(),
        },
    };
    let now = view.fingerprint();
    let tip = (view.state.drag.is_none() && !hands.mouse.pressed(left))
        .then(|| hot.and_then(|a| view.tip(a)))
        .flatten();
    let redraw = now != view.state.drawn;
    if redraw {
        let missing: Vec<String> = view
            .icons()
            .into_iter()
            .filter(|i| !i.is_empty() && !view.state.icons.contains_key(i))
            .collect();
        for icon in missing {
            let picture = super::wardrobe_ui::load_icon(&install.0, &icon).map(|i| images.add(i));
            view.state.icons.insert(icon, picture);
        }
        view.state.drawn = now;
        commands
            .entity(root)
            .despawn_children()
            .with_children(|root| view.draw(root));
    }

    // The tooltip and the dragged icon follow the mouse.
    let at = cursor.map(|c| c / window.scale_factor() / ui);
    if view.state.tip.as_ref().map(|t| &t.0) != tip.as_ref() {
        if let Some((_, entity)) = view.state.tip.take() {
            commands.entity(entity).despawn();
        }
        if let (Some(tip), Some(at)) = (tip, at) {
            let entity = view.spawn_tip(&mut commands, Floating, &tip, at, logical);
            view.state.tip = Some((tip, entity));
        }
    } else if let (Some((_, entity)), Some(at)) = (&view.state.tip, at)
        && let Ok(mut node) = nodes.floating.get_mut(*entity)
    {
        kit::place_tip(&mut node, at, logical);
    }
    match (&view.state.drag, view.state.ghost, at) {
        (Some(drag), None, Some(at)) => {
            let ghost = view.spawn_ghost(&mut commands, &drag.icon, at);
            view.state.ghost = Some(ghost);
        }
        (Some(_), Some(ghost), Some(at)) => {
            if let Ok(mut node) = nodes.floating.get_mut(ghost) {
                draw::place_ghost(&mut node, at, scale);
            }
        }
        (None, Some(ghost), _) => {
            commands.entity(ghost).despawn();
            view.state.ghost = None;
        }
        _ => {}
    }
}

/// The item in a bag slot, counted from 1.
fn bag_item(inventory: &PlayerInventory, slot: u32) -> Option<&flash_hud::panels::ItemEntry> {
    inventory.bag.get(slot.checked_sub(1)? as usize)?.as_ref()
}

/// The icon a node gives to a drag.
fn draggable(
    action: Action,
    o: &Overlay,
    inventory: &PlayerInventory,
    feed: &Feed,
) -> Option<Drag> {
    let item = |item: &flash_hud::panels::ItemEntry, from| Drag {
        id: item.id,
        from,
        icon: item.icon.clone(),
    };
    match action {
        Action::Bag(slot) => bag_item(inventory, slot).map(|i| item(i, con::CON_DRAGGER_INVENTORY)),
        Action::Gear(slot) => inventory.equipped[usize::from(slot) - 1]
            .as_ref()
            .map(|i| item(i, con::CON_DRAGGER_PLAYER_EQUIPMENT)),
        Action::Mission(id) => o
            .mission_items
            .iter()
            .find(|i| i.id == id)
            .map(|i| item(i, con::CON_DRAGGER_INVENTORY_QUEST)),
        Action::Ability(id) => feed
            .bar
            .iter()
            .find(|s| s.id == id && !s.ability.is_passive)
            .map(|s| Drag {
                id,
                from: con::CON_DRAGGER_ABILITY_PANEL,
                icon: s.ability.icon.clone(),
            }),
        _ => None,
    }
}

/// The slot an icon is dropped in, and SWTOR's name for its panel. Mission
/// items and abilities have no place in these windows.
fn target(from: u32, hot: Option<Action>) -> Option<(u32, u32)> {
    if !matches!(
        from,
        con::CON_DRAGGER_INVENTORY | con::CON_DRAGGER_PLAYER_EQUIPMENT
    ) {
        return None;
    }
    match hot? {
        Action::Bag(slot) => Some((slot, con::CON_DRAGGER_INVENTORY)),
        Action::Gear(slot) if from == con::CON_DRAGGER_INVENTORY => {
            Some((u32::from(slot), con::CON_DRAGGER_PLAYER_EQUIPMENT))
        }
        Action::OutfitSlot(slot) => Some((u32::from(slot), con::CON_DRAGGER_PLAYER_OUTFIT)),
        _ => None,
    }
}

/// The button came up with an icon in hand.
fn drop_icon(
    drag: &Drag,
    hot: Option<Action>,
    top: Option<&str>,
    state: &mut SheetState,
    o: &mut Overlay,
) {
    if let Some((slot, panel)) = target(drag.from, hot) {
        send(o, "cmdDragIconEnd", vec![number(slot), number(panel)]);
    } else if top == Some(game_windows::VENDOR_ID) && drag.from == con::CON_DRAGGER_INVENTORY {
        // Sold, as by SWTOR's own vendor window.
        send(
            o,
            "cmdDragIconEnd",
            vec![number(-1.0), number(con::CON_DRAGGER_VENDOR_SALE)],
        );
    } else if hot.is_some() || top.is_some() {
        send(o, "cmdDragIconClear", vec![]);
    } else if o.thread.cursor_over() {
        // The HUD's own dragger drops it on what is under the mouse.
        state.drop_on_hud(o);
    } else if drag.from == con::CON_DRAGGER_ABILITY_PANEL {
        send(o, "cmdDragIconClear", vec![]);
    } else {
        // Dropped on the world: the game asks whether to destroy the item.
        send(
            o,
            "cmdDragIconEnd",
            vec![number(-1.0), number(con::CON_DRAGGER_NONE)],
        );
    }
}

fn view_by(action: Action, room: &mut VirtualRoomState) {
    match action {
        Action::Zoom(by) => room.scroll_zoom(by),
        Action::Turn(by) => room.rotate(by),
        _ => {}
    }
}

/// Does what a left click asks.
fn act(
    action: Action,
    state: &mut SheetState,
    o: &mut Overlay,
    game: &mut crate::Game,
    outfits: &Outfits,
    inventory: &PlayerInventory,
    room: Option<&mut VirtualRoomState>,
) {
    let quiet = matches!(
        action,
        Action::Block
            | Action::Preview
            | Action::Number(_)
            | Action::Alignment
            | Action::Gear(_)
            | Action::Bag(_)
            | Action::Mission(_)
            | Action::OutfitSlot(_)
            | Action::TreeAbility(_)
            | Action::Ability(_)
            | Action::Track(_)
            | Action::Missing(_)
    );
    if !quiet {
        crate::ui_sound::request("play_gui_interface_buttonclick");
    }
    match action {
        Action::Tab(tab) => {
            state.tab = tab;
            state.details = false;
        }
        Action::Side(side) => state.side = side,
        Action::AbilityList(on) => state.ability_list = on,
        Action::SortMenu => state.sort_menu = !state.sort_menu,
        Action::Sort(order) => {
            state.sort_menu = false;
            send(o, "cmdRequestInventorySort", vec![number(order)]);
        }
        Action::Details => state.details = !state.details,
        Action::Zoom(_) | Action::Turn(_) => {
            if let Some(room) = room {
                view_by(action, room);
            }
        }
        Action::Weapon => {
            if let Some(room) = room {
                room.weapon_drawn = !room.weapon_drawn;
                game.holster = true;
            }
        }
        Action::ResetView => {
            if let Some(room) = room {
                room.reset();
            }
        }
        Action::Helmet => send(
            o,
            "cmdSocialHideHelmet",
            vec![Value::Bool(true), Value::Bool(!inventory.hide_helmet)],
        ),
        Action::Outfit(id) => send(o, "cmdActivateOutfit", vec![number(id)]),
        Action::OutfitStar(id) => {
            let on = outfits
                .list
                .get(id as usize - 1)
                .is_some_and(|x| x.favorite);
            send(
                o,
                "cmdToggleOutfitFavorite",
                vec![number(id), Value::Bool(!on)],
            );
        }
        Action::OutfitName(id) => {
            state.typing = Typing::Outfit(id);
            state.text = outfits
                .list
                .get(id as usize - 1)
                .map(|x| x.name.clone())
                .unwrap_or_default();
        }
        Action::OutfitCopy(id) => send(o, "cmdCopyCurrentOutfit", vec![number(id)]),
        Action::AddOutfit => send(o, "cmdOutfitExpand", vec![]),
        Action::ShowGear => {
            if outfits.active == 0 {
                send(o, "cmdActivateOutfit", vec![number(1)]);
            } else {
                send(o, "cmdActivateEquipment", vec![]);
            }
        }
        Action::Unify => send(o, "cmdUnifyAppearanceToChest", vec![Value::Bool(true)]),
        Action::Corruption => send(
            o,
            "cmdSetPlayerDarkSideCorruptionVisibility",
            vec![Value::Bool(!inventory.dark_side_corruption)],
        ),
        Action::Apply => send(o, "cmdCommitModifiedOutfit", vec![]),
        Action::Discard => send(o, "cmdDiscardModifiedOutfit", vec![]),
        Action::Style(id) => send(o, "cmdCommitAdvancedClass", vec![id_value(id)]),
        Action::Discipline(id) => send(o, "cmdCommitDiscipline", vec![id_value(id)]),
        Action::Choice { id, level } => send(
            o,
            "cmdsSetDisciplineChoice",
            vec![id_value(id), number(level as f64)],
        ),
        Action::Search => state.typing = Typing::Search,
        Action::Loadout(slot) => {
            if state.loadout == slot {
                send(o, "cmdLoadPlayerLoadout", vec![number(slot)]);
            }
            state.loadout = slot;
        }
        Action::LoadoutName(slot) => {
            let g = &game.menu.gameplay;
            state.typing = Typing::Loadout(slot);
            state.text =
                crate::charselect::current_loadout_state(g.loadout, g.discipline, g.utilities)
                    .slots
                    .iter()
                    .find(|s| s.slot == slot)
                    .map(|s| s.name.clone())
                    .unwrap_or_default();
        }
        Action::LoadoutCopy(slot) => {
            send(o, "cmdCopyActivePlayerLoadout", vec![number(slot)]);
        }
        Action::NewLoadout => send(o, "cmdCreatePlayerLoadout", vec![]),
        Action::Role(role) => send(o, "cmdSetCompanionRole", vec![number(0), number(role)]),
        _ => {}
    }
}

/// Puts what is typed where it goes. Enter keeps a new name, Escape does not.
fn write<'a>(
    state: &mut SheetState,
    o: &mut Overlay,
    keys: impl Iterator<Item = &'a KeyboardInput>,
) {
    for key in keys {
        if state.typing == Typing::Nothing || key.state != ButtonState::Pressed {
            continue;
        }
        let text = if state.typing == Typing::Search {
            &mut state.search
        } else {
            &mut state.text
        };
        match key.key_code {
            KeyCode::Escape => state.typing = Typing::Nothing,
            KeyCode::Enter | KeyCode::NumpadEnter => {
                let name = state.text.trim().to_string();
                match std::mem::take(&mut state.typing) {
                    Typing::Outfit(id) => send(
                        o,
                        "cmdConfirmRequestSetOutfitName",
                        vec![number(id), Value::String(name)],
                    ),
                    Typing::Loadout(slot) => send(
                        o,
                        "cmdSetPlayerLoadoutName",
                        vec![number(slot), Value::String(name)],
                    ),
                    _ => {}
                }
            }
            KeyCode::Backspace => {
                text.pop();
            }
            _ => {
                if let Some(typed) = &key.text {
                    text.extend(typed.chars().filter(|c| !c.is_control()));
                    *text = text.chars().take(LONGEST_TEXT).collect();
                }
            }
        }
        state.first.remove(&List::Abilities);
    }
}

/// Keeps the COMBAT STYLE tab's records read, away from the frame.
fn read_styles(
    state: &mut SheetState,
    game: &crate::Game,
    install: &viewer::SharedInstall,
    catalog: Option<&viewer::SharedCatalog>,
) {
    if let Some((_, task)) = &mut state.reading
        && let Some(read) =
            bevy::tasks::block_on(bevy::tasks::futures_lite::future::poll_once(task))
    {
        let key = state.reading.take().map(|r| r.0);
        if let (Some(key), Some(styles)) = (key, read) {
            state.styles = Some((key, styles));
        }
    }
    let Some(catalog) = catalog else { return };
    let gameplay = &game.menu.gameplay;
    let loadouts = crate::charselect::current_loadout_state(
        gameplay.loadout,
        gameplay.discipline,
        gameplay.utilities,
    );
    let chosen = gameplay.chosen();
    // A kit from another class shows its own class's styles.
    let class = crate::charselect::origin_key()
        .filter(|c| super::discipline::style_matches_origin(c, chosen.advanced))
        .unwrap_or(gameplay.loadout_key());
    let key = StylesKey {
        class: class.to_string(),
        chosen,
        own: [loadouts.first_style, loadouts.second_style],
        second_unlocked: loadouts.second_style_unlocked,
        slots: gameplay.utilities,
    };
    if state.reading.is_some() || state.styles.as_ref().is_some_and(|(k, _)| *k == key) {
        return;
    }
    let (install, catalog, asked) = (install.0.clone(), catalog.0.clone(), key.clone());
    let task = bevy::tasks::AsyncComputeTaskPool::get()
        .spawn(async move { data::read_styles(&install, &catalog, &asked) });
    state.reading = Some((key, task));
}

#[cfg(test)]
mod tests;
