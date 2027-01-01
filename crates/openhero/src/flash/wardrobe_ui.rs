//! The Wardrobe: a window of Bevy UI for choosing how the character's gear
//! looks. It changes the same outfits as SWTOR's Outfitter tab
//! ([`super::outfitter::Outfits`]): a look or a colour picked here is a
//! pending change, which the body and the preview wear at once and Apply
//! keeps for the Outfitter's own price.
//!
//! On the left are the outfit and its nine slots, in the middle the
//! character, and on the right the looks for the slot picked and its two
//! colours: the game's garment hues, or any colour mixed with the sliders.

use std::collections::HashMap;

use bevy::input::ButtonState;
use bevy::input::keyboard::KeyboardInput;
use bevy::prelude::*;
use bevy::ui::{ComputedNode, UiGlobalTransform};
use bevy::window::PrimaryWindow;
use swtor_world::wardrobe::{FIRST_WEAPON, Origin, Source, Style};

use super::docks::{modern_window_dock_frac, rust_frame_spec_at};
use super::outfitter::{OUTFIT_TO_GEAR, Outfits, Stamp, Tint, WeaponClass};
use super::ui_theme::{self, ButtonKind};
use super::wardrobe::{Collection, Styles};
use super::window_frame::{FrameMenus, RustFrameChrome, RustFrameSpec, RustWindowFrames};
use super::{GameUiFont, Overlay, inventory_ui::PlayerInventory};
use crate::menu_focus::{
    Axis, Dir, MenuAct, MenuHand, MenuTarget, Neighbour, TargetId, WindowTraits,
};
use crate::portrait::VirtualRoomState;

/// Custom Flash menu ID for the SWTOR `DockedPanel` shell hosting the Wardrobe.
pub(crate) const WARDROBE_ID: &str = "openhero_wardrobe";

pub(crate) const SHELL_SIZE: [f32; 2] = [1360.0, 840.0];
/// The height the window is laid out for, in UI pixels.
const DESIGN_HEIGHT: f32 = 740.0;

const STYLE_COLUMNS: usize = 5;
const STYLES_PER_PAGE: usize = STYLE_COLUMNS * 4;
const HUES_PER_PAGE: usize = 66;
const LONGEST_TEXT: usize = 32;
/// How far one press of the D-pad moves a colour slider.
const MIX_STEP: f32 = 0.02;
/// How fast the right stick turns the character, in radians in a second.
const TURN_SPEED: f32 = 2.5;
/// How fast it zooms, in wheel notches in a second.
const ZOOM_SPEED: f32 = 6.0;

const SLOT_NAMES: [&str; 9] = [
    "Head",
    "Hands",
    "Waist",
    "Legs",
    "Feet",
    "Wrists",
    "Chest",
    "Main Hand",
    "Off Hand",
];
/// The slots from the head down, as the list shows them.
const SLOT_ORDER: [usize; 9] = [0, 6, 5, 1, 2, 3, 4, 7, 8];

/// Builds the [`RustFrameSpec`] for the Wardrobe window.
pub(crate) fn frame_spec(saved_position: Option<[f32; 2]>) -> RustFrameSpec {
    rust_frame_spec_at(
        WARDROBE_ID,
        "WARDROBE",
        RustFrameChrome::DockedPanel,
        SHELL_SIZE,
        saved_position,
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub(crate) enum Typing {
    #[default]
    Nothing,
    Search,
    Rename,
}

/// What decides which looks are listed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Listed {
    slot: usize,
    search: String,
    collected_only: bool,
    origin: Option<Origin>,
    all: bool,
    changes: u64,
    class: Option<u64>,
    /// The weapon in the slot's hand (its class), for a weapon slot.
    weapon: Option<WeaponClass>,
}

#[derive(Resource, Default)]
pub(crate) struct WardrobeState {
    root: Option<Entity>,
    slot: usize,
    /// The half the colours go on: 0 the primary, 1 the secondary.
    half: usize,
    style_page: usize,
    hue_page: usize,
    collected_only: bool,
    /// The only origin whose looks are listed; none for all of them.
    origin: Option<Origin>,
    search: String,
    rename: String,
    typing: Typing,
    /// The class record of an origin, looked up once.
    class: Option<(&'static str, Option<u64>)>,
    listed: Option<Listed>,
    /// The looks listed, by their place in the wardrobe, and how many of
    /// the slot's looks are collected and there are.
    list: Vec<u32>,
    counts: (usize, usize),
    /// The sliders' hue, saturation and brightness, each 0 to 1.
    mix: [f32; 3],
    /// The slider the mouse holds.
    sliding: Option<usize>,
    turning: Option<Vec2>,
    icons: HashMap<String, Option<Handle<Image>>>,
    drawn: u64,
    /// Something was changed since the window opened.
    dressed: bool,
}

#[derive(Component, Clone, Copy, PartialEq)]
pub(crate) enum Action {
    Slot(usize),
    ClearSlot(usize),
    Outfit(i32),
    ShowGear,
    Focus(Typing),
    CollectedOnly,
    From(Option<Origin>),
    StylePage(i32),
    Style(u32),
    Half(usize),
    HuePage(i32),
    Hue(u32),
    Original,
    MatchChest,
    Turn(f32),
    Weapon,
    Helmet,
    Apply,
    Discard,
}

/// A part of the window for the shared menu focus.
fn target(id: impl Into<TargetId>, list: &str) -> MenuTarget {
    MenuTarget::new(WARDROBE_ID, id).in_list(list)
}

fn slot_id(slot: usize) -> TargetId {
    TargetId::of("slot", SLOT_NAMES[slot])
}

fn mix_id(which: usize) -> TargetId {
    TargetId::of("mix", which)
}

/// The slot `by` rows below `slot` in the list of slots, or `None` at its end.
fn slot_beside(slot: usize, by: i32) -> Option<usize> {
    let at = SLOT_ORDER.iter().position(|s| *s == slot)?;
    let at = at.checked_add_signed(by as isize)?;
    SLOT_ORDER.get(at).copied()
}

/// The target of a button or a pill. The looks, the slots and the hues have
/// their own. `ClearSlot` has none, because X on the slot's row does it.
fn button_target(action: Action) -> Option<MenuTarget> {
    let side = |by: bool| if by { "next" } else { "previous" };
    Some(match action {
        Action::Outfit(by) => {
            target(TargetId::of("outfit", side(by > 0)), "outfit").click("Change outfit")
        }
        Action::Focus(Typing::Rename) => target("rename", "outfit").click("Rename").text(),
        Action::ShowGear => target("show_gear", "outfit").click("Show gear"),
        Action::Turn(by) => target(TargetId::of("turn", side(by > 0.0)), "preview").click("Turn"),
        Action::Weapon => target("weapon", "preview").click("Draw or holster"),
        Action::Helmet => target("helmet", "preview").click("Show or hide"),
        Action::CollectedOnly => target("collected_only", "search").click("Filter"),
        Action::StylePage(by) => {
            target(TargetId::of("style_page", side(by > 0)), "search").click("Turn page")
        }
        Action::From(origin) => {
            target(TargetId::of("from", format!("{origin:?}")), "origins").click("Filter")
        }
        Action::Half(half) => target(TargetId::of("half", half), "tints").click("Choose"),
        Action::Original => target("original", "tints").click("Use original color"),
        Action::MatchChest => target("match_chest", "tints").click("Match chest"),
        Action::HuePage(by) => {
            target(TargetId::of("hue_page", side(by > 0)), "tints").click("Turn page")
        }
        Action::Discard => target("discard", "footer").click("Discard"),
        Action::Apply => target("apply", "footer").click("Apply"),
        Action::Slot(_)
        | Action::ClearSlot(_)
        | Action::Focus(_)
        | Action::Style(_)
        | Action::Hue(_) => return None,
    })
}

#[derive(Component)]
pub(crate) struct WardrobeDockRoot;

/// A colour slider's track: 0 hue, 1 saturation, 2 brightness.
#[derive(Component)]
pub(crate) struct Slider(usize);
/// The mark on a slider's track.
#[derive(Component)]
pub(crate) struct Mark(usize);
/// The swatch and the text that show the colour being mixed.
#[derive(Component)]
pub(crate) struct MixSwatch;
#[derive(Component)]
pub(crate) struct MixText;
#[derive(Component)]
pub(crate) struct Viewport;
#[derive(Component)]
pub(crate) struct StyleGrid;

fn hsv_to_rgb([h, s, v]: [f32; 3]) -> [u8; 3] {
    let channel = |n: f32| {
        let k = (n + h.rem_euclid(1.0) * 6.0) % 6.0;
        let c = v - v * s * k.min(4.0 - k).clamp(0.0, 1.0);
        (c * 255.0).round().clamp(0.0, 255.0) as u8
    };
    [channel(5.0), channel(3.0), channel(1.0)]
}

fn rgb_to_hsv(rgb: [u8; 3]) -> [f32; 3] {
    let [r, g, b] = rgb.map(|c| f32::from(c) / 255.0);
    let max = r.max(g).max(b);
    let spread = max - r.min(g).min(b);
    if spread <= 0.0 {
        return [0.0, 0.0, max];
    }
    let sixth = if max == r {
        ((g - b) / spread).rem_euclid(6.0)
    } else if max == g {
        (b - r) / spread + 2.0
    } else {
        (r - g) / spread + 4.0
    };
    [sixth / 6.0, spread / max, max]
}

fn colour([r, g, b]: [u8; 3]) -> Color {
    Color::srgb_u8(r, g, b)
}

/// The colour a tint shows as; none for the item's own.
fn tint_rgb(tint: Tint, styles: Option<&Styles>) -> Option<[u8; 3]> {
    match tint {
        Tint::Original => None,
        Tint::Custom(rgb) => Some(rgb),
        Tint::Palette(id) => styles?.hues.iter().find(|h| h.id == id).map(|h| h.rgb),
    }
}

/// `garmenthue_bh_h01_p` as a player reads it.
fn hue_name(name: &str) -> String {
    let name = name.to_ascii_lowercase();
    let name = name.strip_prefix("garmenthue_").unwrap_or(&name);
    name.replace('_', " ")
}

fn quality_colour(quality: u32) -> Color {
    // `itmBaseQuality`, as the item tooltips colour it.
    match quality {
        q if q >= 5 => Color::srgb(0.95, 0.75, 0.20),
        4 => Color::srgb(0.68, 0.36, 0.95),
        3 => Color::srgb(0.24, 0.62, 0.98),
        2 => Color::srgb(0.28, 0.86, 0.34),
        _ => Color::srgb(0.75, 0.80, 0.86),
    }
}

/// The looks `want` lists, sorted by the displayed item's name, and how
/// many of the slot's looks are collected and there are.
fn listed(
    styles: &Styles,
    want: &Listed,
    has: impl Fn(&Style) -> bool,
) -> (Vec<u32>, (usize, usize)) {
    let words: Vec<String> = want
        .search
        .to_lowercase()
        .split_whitespace()
        .map(str::to_string)
        .collect();
    let mut matched: Vec<(u32, &str, &str)> = Vec::new();
    let mut counts = (0, 0);
    for (i, style) in styles.wardrobe.styles.iter().enumerate() {
        if !style.fits(want.slot) {
            continue;
        }
        let Some(source) = style.source_of(want.class, want.origin) else {
            continue;
        };
        if want.slot >= FIRST_WEAPON
            && !want.weapon.is_some_and(|held| {
                let shown = WeaponClass::classify(Some(&source.record), &source.name);
                WeaponClass::compatible_for_stamp(held, shown)
            })
        {
            continue;
        }
        let has = has(style);
        counts.0 += usize::from(has);
        counts.1 += 1;
        if want.collected_only && !has && !want.all {
            continue;
        }
        let name = source.name.to_lowercase();
        if words.iter().all(|w| name.contains(w)) {
            matched.push((i as u32, &source.name, &style.key));
        }
    }
    matched.sort_by(|a, b| (a.1, a.2).cmp(&(b.1, b.2)));
    let list = matched.into_iter().map(|(i, _, _)| i).collect();
    (list, counts)
}

pub(super) fn stamp_of(source: &Source) -> Stamp {
    super::inventory_ui::remember_item_id(&source.record, source.item);
    Stamp {
        record: source.record.clone(),
        name: source.name.clone(),
        icon: source.icon.clone(),
        quality: source.quality,
    }
}

/// `page` moved by `by`, kept within the pages `len` items take.
fn turned(page: usize, by: i32, len: usize, per_page: usize) -> usize {
    let last = len.saturating_sub(1) / per_page;
    page.saturating_add_signed(by as isize).min(last)
}

type Buttons<'w, 's> = Query<'w, 's, (&'static Interaction, &'static Action), Changed<Interaction>>;
type Marks<'w, 's> = Query<'w, 's, (&'static Mark, &'static mut Node), Without<Slider>>;

/// The window's own nodes, for the mouse and the sliders.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct Nodes<'w, 's> {
    root_q: Query<
        'w,
        's,
        (
            &'static mut Node,
            &'static mut Visibility,
            &'static mut GlobalZIndex,
        ),
        (With<WardrobeDockRoot>, Without<Mark>),
    >,
    buttons: Buttons<'w, 's>,
    sliders: Query<
        'w,
        's,
        (
            &'static Interaction,
            &'static Slider,
            &'static ComputedNode,
            &'static UiGlobalTransform,
        ),
    >,
    marks: Marks<'w, 's>,
    swatch: Query<'w, 's, &'static mut BackgroundColor, With<MixSwatch>>,
    text: Query<'w, 's, &'static mut Text, With<MixText>>,
    viewport: Query<'w, 's, (&'static ComputedNode, &'static UiGlobalTransform), With<Viewport>>,
    grid: Query<'w, 's, (&'static ComputedNode, &'static UiGlobalTransform), With<StyleGrid>>,
}

/// What the player's hands do this frame.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct Hands<'w, 's> {
    hand: MenuHand<'w, 's>,
    pointer: Option<Res<'w, crate::menu_focus::MenuPointer>>,
    menus: FrameMenus<'w, 's>,
    time: Res<'w, Time<Real>>,
    typed: MessageReader<'w, 's, KeyboardInput>,
    windows: Query<'w, 's, &'static Window, With<PrimaryWindow>>,
}

/// What the window reads and does not change.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct Facts<'w> {
    collection: Res<'w, Collection>,
    taxis: Option<Res<'w, crate::taxi::Taxis>>,
    install: Option<Res<'w, viewer::SharedInstall>>,
    catalog: Option<Res<'w, viewer::SharedCatalog>>,
    ui_scale: Res<'w, UiScale>,
    font: Option<Res<'w, GameUiFont>>,
}

/// Runs the window: opens and closes it, does what is clicked and typed, and
/// draws it again when what it shows has changed.
#[allow(clippy::too_many_arguments)]
pub(super) fn update(
    mut commands: Commands,
    overlay: Option<ResMut<Overlay>>,
    mut game: ResMut<crate::Game>,
    mut state: ResMut<WardrobeState>,
    mut outfits: ResMut<Outfits>,
    mut inventory: ResMut<PlayerInventory>,
    mut room: Option<ResMut<VirtualRoomState>>,
    mut builder: Option<ResMut<viewer_bodies::TestBodyBuilder>>,
    mut images: ResMut<Assets<Image>>,
    facts: Facts,
    mut nodes: Nodes,
    mut hands: Hands,
    mut rust_frames: ResMut<RustWindowFrames>,
) {
    let Some(mut overlay) = overlay else { return };
    let state = &mut *state;
    let mut is_open = overlay.windows.is_open(WARDROBE_ID);
    if is_open
        && (!overlay.shown
            || overlay.char_sheet_open
            || game.talk.is_some()
            || game.creating
            || crate::ccs::active()
            || crate::charselect::active())
    {
        overlay.windows.set_open(WARDROBE_ID, false);
        rust_frames.close(WARDROBE_ID);
        is_open = false;
    }
    overlay.wardrobe_open = is_open;
    if !is_open {
        hands.typed.clear();
        hands.menus.clear();
        if let Some(root) = state.root.take() {
            commands.entity(root).despawn();
            if outfits.pending.is_some() {
                outfits.discard();
            }
            // SWTOR's character sheet, opened over the window, has the
            // preview. OpenHero's own asks for it again, at its own size.
            if let Some(room) = room.as_deref_mut()
                && !overlay.char_sheet_open
            {
                room.deactivate();
                if std::mem::take(&mut room.weapon_drawn) {
                    game.holster = true;
                }
            }
            if std::mem::take(&mut state.dressed)
                && let Some(builder) = builder.as_deref_mut()
            {
                let bytes = builder.library.release_decoded();
                info!(
                    "wardrobe: released {:.0} MB of textures from system memory",
                    bytes as f64 / 1.0e6
                );
            }
            state.icons.clear();
            state.typing = Typing::Nothing;
            state.sliding = None;
            state.turning = None;
            overlay.wardrobe_typing = false;
        }
        return;
    }
    let (Some(install), Ok(window)) = (facts.install.as_deref(), hands.windows.single()) else {
        return;
    };
    let opened = state.root.is_none();
    let root = *state.root.get_or_insert_with(|| spawn_root(&mut commands));
    if opened {
        state.listed = None;
        state.drawn = 0;
    }

    // Hide docked Bevy content whenever a modal (Escape menu, dialog,
    // defeat window) is open on top, or before the Rust frame publishes bounds.
    let stage = Vec2::new(window.width().max(1.0), window.height().max(1.0));
    let dock = (!overlay.modal_open())
        .then(|| modern_window_dock_frac(&rust_frames, stage, WARDROBE_ID))
        .flatten();
    let Some(place) = dock else {
        if let Ok((_, mut vis, _)) = nodes.root_q.get_mut(root)
            && *vis != Visibility::Hidden
        {
            *vis = Visibility::Hidden;
        }
        state.typing = Typing::Nothing;
        state.sliding = None;
        state.turning = None;
        overlay.wardrobe_typing = false;
        hands.typed.clear();
        hands.menus.clear();
        return;
    };
    if let Ok((mut node, mut vis, mut z)) = nodes.root_q.get_mut(root) {
        node.left = Val::Percent(place[0] * 100.0);
        node.top = Val::Percent(place[1] * 100.0);
        node.width = Val::Percent((place[2] - place[0]).max(0.001) * 100.0);
        node.height = Val::Percent((place[3] - place[1]).max(0.001) * 100.0);
        z.set_if_neq(GlobalZIndex(rust_frames.content_z_index(WARDROBE_ID)));
        if *vis != Visibility::Visible {
            *vis = Visibility::Visible;
        }
    }

    // --- What the player does ---
    let styles = facts.collection.styles.clone();
    let mut actions: Vec<Action> = nodes
        .buttons
        .iter()
        .filter(|(i, _)| **i == Interaction::Pressed)
        .map(|(_, a)| *a)
        .collect();
    let is_pad = hands.menus.is_pad();
    for press in hands.menus.presses(WARDROBE_ID) {
        match press.act {
            MenuAct::LeaveText => state.typing = Typing::Nothing,
            MenuAct::Tab(by) => {
                if let Some(slot) = slot_beside(state.slot, by) {
                    actions.push(Action::Slot(slot));
                    // A focus on the list of slots goes along.
                    let on_slot = |id: &TargetId| id.as_str().starts_with("slot/");
                    if hands.menus.focused(WARDROBE_ID).is_some_and(on_slot) {
                        hands.menus.go_to(WARDROBE_ID, slot_id(slot));
                    }
                }
            }
            MenuAct::Page(by) => actions.push(Action::StylePage(by)),
            MenuAct::Adjust(dir) => {
                let which = (0..3).find(|n| Some(mix_id(*n)) == press.target);
                if let Some(which) = which {
                    let mix = &mut state.mix[which];
                    *mix = (*mix + dir.sign() as f32 * MIX_STEP).clamp(0.0, 1.0);
                    let rgb = hsv_to_rgb(state.mix);
                    set_tint(state, &mut outfits, Tint::Custom(rgb));
                }
            }
            _ => {}
        }
    }
    // X on a slot's row. The right mouse button does nothing here.
    if is_pad
        && hands.hand.just_pressed(MouseButton::Right)
        && let Some(id) = hands.menus.focused(WARDROBE_ID)
        && let Some(slot) = SLOT_ORDER.into_iter().find(|s| slot_id(*s) == *id)
        && outfits
            .shown_look()
            .as_ref()
            .is_some_and(|l| l.stamps[slot].is_some())
    {
        actions.push(Action::ClearSlot(slot));
    }
    let cursor = hands.hand.cursor_physical();
    let over = |(node, at): (&ComputedNode, &UiGlobalTransform)| {
        cursor.is_some_and(|c| node.contains_point(*at, c))
    };
    let over_viewport = nodes.viewport.single().is_ok_and(over);
    let over_grid = nodes.grid.single().is_ok_and(over);
    if hands.hand.just_pressed(MouseButton::Left) {
        if over_viewport {
            state.turning = cursor;
        }
        // A click beside the text box leaves it.
        if !actions.iter().any(|a| matches!(a, Action::Focus(_))) && !hands.menus.keyboard_open() {
            state.typing = Typing::Nothing;
        }
    }
    if !hands.hand.pressed(MouseButton::Left) {
        state.turning = None;
    }
    let notches = hands.hand.scroll().delta.y;
    // The stick belongs to the window with the focus, or to the free pointer.
    let free = hands.pointer.as_deref().is_some_and(|p| p.free().is_some());
    let stick = if !free && hands.menus.focused(WARDROBE_ID).is_some() {
        hands.hand.stick()
    } else {
        Vec2::ZERO
    };
    let seconds = hands.time.delta_secs().min(0.1);
    if let Some(room) = room.as_deref_mut() {
        if let (Some(from), Some(to)) = (state.turning, cursor)
            && from != to
        {
            room.drag(to.x - from.x, from.y - to.y);
            state.turning = Some(to);
        }
        if over_viewport && notches != 0.0 {
            room.scroll_zoom(notches.signum());
        }
        // The right stick turns the character, or zooms in and out. The
        // larger tilt counts, so a turn does not zoom a little as well.
        if stick != Vec2::ZERO && stick.x.abs() > stick.y.abs() {
            room.rotate(stick.x * TURN_SPEED * seconds);
        } else if stick != Vec2::ZERO {
            room.scroll_zoom(stick.y * ZOOM_SPEED * seconds);
        }
    }
    if over_grid && notches != 0.0 {
        actions.push(Action::StylePage(if notches > 0.0 { -1 } else { 1 }));
    }
    let mut renamed = false;
    for key in hands.typed.read() {
        if state.typing == Typing::Nothing || key.state != ButtonState::Pressed {
            continue;
        }
        match key.key_code {
            KeyCode::Escape => state.typing = Typing::Nothing,
            KeyCode::Enter | KeyCode::NumpadEnter => {
                renamed = state.typing == Typing::Rename;
                state.typing = Typing::Nothing;
            }
            code => {
                let text = if state.typing == Typing::Search {
                    &mut state.search
                } else {
                    &mut state.rename
                };
                if code == KeyCode::Backspace {
                    text.pop();
                } else if let Some(typed) = &key.text {
                    text.extend(typed.chars().filter(|c| !c.is_control()));
                    *text = text.chars().take(LONGEST_TEXT).collect();
                }
            }
        }
    }
    if renamed {
        let (id, name) = (outfits.active, state.rename.trim().to_string());
        outfits.rename(id, &name);
    }
    for action in actions {
        if !matches!(action, Action::StylePage(_)) || !over_grid {
            crate::ui_sound::request("play_gui_interface_buttonclick");
        }
        match action {
            Action::Slot(slot) => {
                state.slot = slot;
                state.style_page = 0;
            }
            Action::ClearSlot(slot) => outfits.set_style(slot, None, false),
            Action::Outfit(by) => {
                let count = outfits.unlocked as i32 + 1;
                let next = (outfits.active as i32 + by).rem_euclid(count) as u32;
                outfits.activate(next);
            }
            Action::ShowGear => {
                outfits.activate(0);
            }
            Action::Focus(typing) => {
                state.typing = typing;
                if typing == Typing::Rename {
                    state.rename = outfit_name(&outfits);
                }
            }
            Action::CollectedOnly => {
                state.collected_only = !state.collected_only;
                state.style_page = 0;
            }
            Action::From(origin) => {
                state.origin = origin;
                state.style_page = 0;
            }
            Action::StylePage(by) => {
                state.style_page = turned(state.style_page, by, state.list.len(), STYLES_PER_PAGE);
            }
            Action::Style(i) => {
                let Some(styles) = styles.as_deref() else {
                    continue;
                };
                let class = state.listed.as_ref().and_then(|l| l.class);
                if let Some(style) = styles.wardrobe.styles.get(i as usize)
                    && let Some(source) = style.source_of(class, state.origin)
                {
                    let locked =
                        !game.menu.gameplay.unlock_all_appearances && !facts.collection.has(style);
                    outfits.set_style(state.slot, Some(stamp_of(source)), locked);
                    state.dressed = true;
                }
            }
            Action::Half(half) => state.half = half,
            Action::HuePage(by) => {
                let len = styles.as_ref().map_or(0, |s| s.hues.len());
                state.hue_page = turned(state.hue_page, by, len, HUES_PER_PAGE);
            }
            Action::Hue(id) => set_tint(state, &mut outfits, Tint::Palette(id)),
            Action::Original => set_tint(state, &mut outfits, Tint::Original),
            Action::MatchChest => {
                outfits.set_colours(|c| c.match_chest = !c.match_chest);
                state.dressed = true;
            }
            Action::Turn(by) => {
                if let Some(room) = room.as_deref_mut() {
                    room.rotate(by);
                }
            }
            Action::Weapon => {
                if let Some(room) = room.as_deref_mut() {
                    room.weapon_drawn = !room.weapon_drawn;
                    game.holster = true;
                }
            }
            Action::Helmet => {
                inventory.hide_helmet = !inventory.hide_helmet;
                inventory.dirty = true;
            }
            Action::Apply => {
                super::outfitter::take_command("cmdCommitModifiedOutfit", &[]);
            }
            Action::Discard => outfits.discard(),
        }
    }
    if !overlay.wardrobe_open {
        // Put away next frame.
        return;
    }

    // The sliders: the mark follows the mouse, and the piece takes the
    // colour when the button comes up.
    if hands.hand.just_pressed(MouseButton::Left) {
        state.sliding = nodes
            .sliders
            .iter()
            .find(|(_, _, node, at)| over((node, at)))
            .map(|(_, slider, _, _)| slider.0);
    }
    if let Some(which) = state.sliding {
        if let Some(cursor) = cursor
            && let Some((_, _, node, at)) = nodes.sliders.iter().find(|s| s.1.0 == which)
            && let Some(p) = node.normalize_point(*at, cursor)
        {
            state.mix[which] = (p.x + 0.5).clamp(0.0, 1.0);
        }
        let rgb = hsv_to_rgb(state.mix);
        for (mark, mut node) in &mut nodes.marks {
            if mark.0 == which {
                node.left = Val::Percent(state.mix[which] * 100.0);
            }
        }
        for mut swatch in &mut nodes.swatch {
            swatch.0 = colour(rgb);
        }
        for mut text in &mut nodes.text {
            text.0 = hex(rgb);
        }
        if !hands.hand.pressed(MouseButton::Left) {
            state.sliding = None;
            set_tint(state, &mut outfits, Tint::Custom(rgb));
        }
    } else if let Some(rgb) = tint_rgb(
        outfits.shown_colours().tints[state.slot][state.half],
        styles.as_deref(),
    ) && hsv_to_rgb(state.mix) != rgb
    {
        state.mix = rgb_to_hsv(rgb);
    }
    overlay.wardrobe_typing = state.typing != Typing::Nothing;

    let traits = WindowTraits {
        own_stick: true,
        has_tabs: true,
        has_pages: true,
        ..default()
    };
    hands.menus.set_traits(WARDROBE_ID, traits);

    // --- What it lists ---
    let origin = super::inventory_ui::origin();
    if state.class.is_none_or(|(of, _)| of != origin)
        && let Some(catalog) = facts.catalog.as_deref()
    {
        let class = super::worn_look::class_id(&install.0, &catalog.0, origin);
        state.class = Some((origin, class));
    }
    let want = Listed {
        slot: state.slot,
        search: state.search.trim().to_string(),
        collected_only: state.collected_only,
        origin: state.origin,
        all: game.menu.gameplay.unlock_all_appearances,
        changes: facts.collection.changes,
        class: state.class.and_then(|(_, class)| class),
        weapon: (state.slot >= FIRST_WEAPON)
            .then(|| {
                let gear = OUTFIT_TO_GEAR[state.slot] as usize - 1;
                let held = inventory.equipped[gear].as_ref()?;
                let record = inventory.item_records.get(&held.id).map(String::as_str);
                Some(WeaponClass::classify(record, &held.name))
            })
            .flatten(),
    };
    if let Some(styles) = styles.as_deref()
        && state.listed.as_ref() != Some(&want)
    {
        if state
            .listed
            .as_ref()
            .is_some_and(|l| l.search != want.search)
        {
            state.style_page = 0;
        }
        (state.list, state.counts) = listed(styles, &want, |s| facts.collection.has(s));
        state.listed = Some(want);
        state.style_page = turned(state.style_page, 0, state.list.len(), STYLES_PER_PAGE);
    }

    // --- Draw ---
    let height = window.height() / facts.ui_scale.0.max(0.1) * (place[3] - place[1]);
    let width = window.width() / facts.ui_scale.0.max(0.1) * (place[2] - place[0]);
    let scale = (height / DESIGN_HEIGHT)
        .min(width / (DESIGN_HEIGHT * 1.75))
        .clamp(0.45, 2.5);
    if let Some(room) = room.as_deref_mut()
        && !room.active
    {
        let physical = |fraction: f32, of: u32| (of as f32 * fraction).round().max(240.0);
        room.activate(
            "rtt_csheet_pc",
            Some((
                physical((place[2] - place[0]) * 0.33, window.physical_width()),
                physical((place[3] - place[1]) * 0.76, window.physical_height()),
            )),
            1.0,
        );
    }
    let level = u32::from(game.player_level.max(1));
    let view = View {
        state,
        styles: styles.as_deref(),
        collection: &facts.collection,
        outfits: &outfits,
        inventory: &inventory,
        credits: facts
            .taxis
            .as_deref()
            .map_or(0, crate::taxi::Taxis::credits),
        cost: outfits.pending_cost(level),
        all: game.menu.gameplay.unlock_all_appearances,
        room: room.as_deref(),
        scale,
        font: facts.font.as_deref().and_then(|f| f.0.clone()),
    };
    let now = view.fingerprint();
    // A slider held keeps its nodes: they are moved, not made again.
    if state.drawn == now || state.sliding.is_some() {
        return;
    }
    let icons = view.page_icons();
    for icon in icons {
        state
            .icons
            .entry(icon)
            .or_insert_with_key(|icon| load_icon(&install.0, icon).map(|image| images.add(image)));
    }
    state.drawn = now;
    let view = View {
        state,
        styles: styles.as_deref(),
        collection: &facts.collection,
        outfits: &outfits,
        inventory: &inventory,
        credits: facts
            .taxis
            .as_deref()
            .map_or(0, crate::taxi::Taxis::credits),
        cost: outfits.pending_cost(level),
        all: game.menu.gameplay.unlock_all_appearances,
        room: room.as_deref(),
        scale,
        font: facts.font.as_deref().and_then(|f| f.0.clone()),
    };
    commands
        .entity(root)
        .despawn_children()
        .with_children(|root| view.draw(root));
}

fn set_tint(state: &mut WardrobeState, outfits: &mut Outfits, tint: Tint) {
    let (slot, half) = (state.slot, state.half);
    if slot >= FIRST_WEAPON {
        return;
    }
    outfits.set_colours(|c| c.tints[slot][half] = tint);
    state.dressed = true;
}

fn hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

pub(super) fn load_icon(install: &tor_vfs::Install, icon: &str) -> Option<Image> {
    let path = format!("/resources/gfx/icons/{}.dds", icon.to_ascii_lowercase());
    let bytes = install.read(&path)?.ok()?;
    viewer::dds::image(&bytes).ok()
}

fn outfit_name(outfits: &Outfits) -> String {
    match outfits.active {
        0 => "Equipped Gear".into(),
        id => outfits
            .list
            .get(id as usize - 1)
            .map(|o| o.name.trim())
            .filter(|n| !n.is_empty())
            .map_or_else(|| format!("Outfit {id}"), str::to_string),
    }
}

fn spawn_root(commands: &mut Commands) -> Entity {
    commands
        .spawn((
            WardrobeDockRoot,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(0.0),
                top: Val::Percent(0.0),
                width: Val::Percent(0.0),
                height: Val::Percent(0.0),
                flex_direction: FlexDirection::Column,
                border_radius: ui_theme::radius(ui_theme::RADIUS_SM),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(ui_theme::PANEL_BG),
            ui_theme::panel_gradient(),
            GlobalZIndex(20),
            Visibility::Hidden,
        ))
        .id()
}

/// Everything one drawing of the window shows.
struct View<'a> {
    state: &'a WardrobeState,
    styles: Option<&'a Styles>,
    collection: &'a Collection,
    outfits: &'a Outfits,
    inventory: &'a PlayerInventory,
    credits: i64,
    cost: i64,
    all: bool,
    room: Option<&'a VirtualRoomState>,
    scale: f32,
    font: Option<Handle<Font>>,
}

type Parent<'a> = ChildSpawnerCommands<'a>;

impl View<'_> {
    fn fingerprint(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        let s = self.state;
        (s.slot, s.half, s.style_page, s.hue_page).hash(&mut h);
        (s.collected_only, s.origin).hash(&mut h);
        (&s.search, &s.rename, s.typing, &s.list, s.counts).hash(&mut h);
        s.mix.map(f32::to_bits).hash(&mut h);
        self.styles.is_some().hash(&mut h);
        self.collection.changes.hash(&mut h);
        (self.outfits.active, self.outfits.unlocked).hash(&mut h);
        outfit_name(self.outfits).hash(&mut h);
        self.outfits.shown_look().hash(&mut h);
        self.outfits.pending.is_some().hash(&mut h);
        for item in self.inventory.equipped.iter() {
            item.as_ref().map(|i| i.id).hash(&mut h);
        }
        self.inventory.hide_helmet.hash(&mut h);
        (self.credits, self.cost, self.all).hash(&mut h);
        if let Some(room) = self.room {
            room.picture.as_ref().map(Handle::id).hash(&mut h);
            room.weapon_drawn.hash(&mut h);
        }
        (self.scale.to_bits(), self.font.is_some()).hash(&mut h);
        h.finish().max(1)
    }

    /// The listed looks of the page shown.
    fn page(&self) -> impl Iterator<Item = (u32, &Style, &Source)> {
        let class = self.state.listed.as_ref().and_then(|l| l.class);
        self.state
            .list
            .iter()
            .skip(self.state.style_page * STYLES_PER_PAGE)
            .take(STYLES_PER_PAGE)
            .filter_map(move |i| {
                let style = self.styles?.wardrobe.styles.get(*i as usize)?;
                Some((*i, style, style.source_of(class, self.state.origin)?))
            })
    }

    fn page_icons(&self) -> Vec<String> {
        self.page()
            .map(|(_, _, source)| source.icon.clone())
            .filter(|icon| !icon.is_empty())
            .collect()
    }

    fn px(&self, n: f32) -> Val {
        Val::Px(n * self.scale)
    }

    fn text(&self, to: &mut Parent, text: impl Into<String>, size: f32, tone: Color) {
        to.spawn(self.words(text, size, tone));
    }

    fn words(&self, text: impl Into<String>, size: f32, tone: Color) -> impl Bundle {
        (
            Text::new(text),
            ui_theme::text_font(self.font.as_ref(), size * self.scale),
            TextColor(tone),
        )
    }

    fn row(&self, gap: f32) -> Node {
        Node {
            align_items: AlignItems::Center,
            column_gap: self.px(gap),
            flex_shrink: 0.0,
            ..default()
        }
    }

    fn button_styled(
        &self,
        to: &mut Parent,
        label: &str,
        action: Action,
        kind: ButtonKind,
        on: bool,
    ) {
        let (bg, border, text_color) = ui_theme::button_colors(kind, on);
        let mut made = to.spawn((
            Node {
                padding: UiRect::axes(self.px(9.0), self.px(4.0)),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: ui_theme::radius(ui_theme::RADIUS_SM),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                flex_shrink: 0.0,
                ..default()
            },
            BackgroundColor(bg),
            BorderColor::all(border),
        ));
        if on {
            made.insert((Button, action, ui_theme::button_gradient(kind)));
            if let Some(target) = button_target(action) {
                made.insert(target);
            }
            match kind {
                ButtonKind::Primary => {
                    made.insert(ui_theme::active_pill_shadow());
                }
                ButtonKind::Gold => {
                    made.insert(ui_theme::gold_glow());
                }
                _ => {}
            }
        }
        made.with_children(|b| {
            self.text(b, label, 12.0, text_color);
        });
    }

    fn pill(&self, to: &mut Parent, label: &str, action: Action, active: bool) {
        let (bg, border, text_color) = ui_theme::pill_colors(active);
        let mut made = to.spawn((
            Button,
            action,
            Node {
                padding: UiRect::axes(self.px(10.0), self.px(4.0)),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: ui_theme::radius(ui_theme::RADIUS_MD),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                flex_shrink: 0.0,
                ..default()
            },
            BackgroundColor(bg),
            BorderColor::all(border),
        ));
        if let Some(target) = button_target(action) {
            made.insert(target);
        }
        if active {
            made.insert((
                ui_theme::pill_active_gradient(),
                ui_theme::active_pill_shadow(),
            ));
        }
        made.with_children(|b| {
            self.text(b, label, 12.0, text_color);
        });
    }

    fn panel(&self, width: f32) -> impl Bundle {
        (
            Node {
                width: Val::Percent(width),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                padding: UiRect::all(self.px(10.0)),
                row_gap: self.px(6.0),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: ui_theme::radius(ui_theme::RADIUS_MD),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(ui_theme::CARD_BG),
            ui_theme::card_gradient(),
            BorderColor::all(ui_theme::BORDER_PANEL),
            ui_theme::card_shadow(),
        )
    }

    fn draw(&self, root: &mut Parent) {
        root.spawn(Node {
            flex_grow: 1.0,
            // The columns take what is left, not what their content asks.
            min_height: Val::Px(0.0),
            column_gap: self.px(8.0),
            padding: UiRect::all(self.px(8.0)),
            ..default()
        })
        .with_children(|body| {
            body.spawn(self.panel(25.0))
                .with_children(|c| self.slots(c));
            body.spawn(self.panel(33.0))
                .with_children(|c| self.preview(c));
            body.spawn(self.panel(42.0)).with_children(|c| {
                self.looks(c);
                self.colours(c);
            });
        });
        self.footer(root);
    }

    fn text_box(&self, to: &mut Parent, typing: Typing, text: &str, hint: &str) {
        let on = self.state.typing == typing;
        let (bg, border) = ui_theme::input_colors(on);
        let (id, list) = match typing {
            Typing::Rename => ("name", "outfit"),
            _ => ("search", "search"),
        };
        to.spawn((
            Button,
            Action::Focus(typing),
            target(id, list).click("Type").text(),
            Node {
                flex_grow: 1.0,
                min_width: self.px(120.0),
                padding: UiRect::axes(self.px(8.0), self.px(4.0)),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: ui_theme::radius(ui_theme::RADIUS_SM),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(bg),
            BorderColor::all(border),
        ))
        .with_children(|b| {
            if on {
                self.text(b, format!("{text}|"), 12.0, ui_theme::TEXT_PRIMARY);
            } else if text.is_empty() {
                self.text(b, hint, 12.0, ui_theme::TEXT_MUTED);
            } else {
                self.text(b, text, 12.0, ui_theme::TEXT_PRIMARY);
            }
        });
    }

    fn slots(&self, to: &mut Parent) {
        let active = self.outfits.active;
        self.text(to, "OUTFIT", 13.0, ui_theme::TEXT_HEADER_CYAN);
        to.spawn(ui_theme::accent_divider_node(ui_theme::BORDER_PANEL));
        to.spawn(self.row(6.0)).with_children(|r| {
            self.button_styled(r, "<", Action::Outfit(-1), ButtonKind::Ghost, true);
            if self.state.typing == Typing::Rename {
                self.text_box(r, Typing::Rename, &self.state.rename, "");
            } else {
                r.spawn(Node {
                    flex_grow: 1.0,
                    justify_content: JustifyContent::Center,
                    overflow: Overflow::clip(),
                    ..default()
                })
                .with_children(|n| {
                    self.text(
                        n,
                        outfit_name(self.outfits),
                        14.0,
                        ui_theme::TEXT_HEADER_GOLD,
                    )
                });
            }
            self.button_styled(r, ">", Action::Outfit(1), ButtonKind::Ghost, true);
        });
        to.spawn(self.row(6.0)).with_children(|r| {
            self.button_styled(
                r,
                "Rename",
                Action::Focus(Typing::Rename),
                if self.state.typing == Typing::Rename {
                    ButtonKind::Primary
                } else {
                    ButtonKind::Secondary
                },
                active != 0,
            );
            self.pill(r, "Show Gear", Action::ShowGear, active == 0);
        });
        let look = self.outfits.shown_look();
        let colours = self.outfits.shown_colours();
        for slot in SLOT_ORDER {
            let stamp = look.as_ref().and_then(|l| l.stamps[slot].as_ref());
            let locked = look.as_ref().is_some_and(|l| l.locked[slot]);
            let gear = self.inventory.equipped[OUTFIT_TO_GEAR[slot] as usize - 1].as_ref();
            let (name, tone) = match (stamp, gear) {
                (Some(s), _) if locked => {
                    (format!("{} (not collected)", s.name), ui_theme::TEXT_DANGER)
                }
                (Some(s), _) => (s.name.clone(), ui_theme::TEXT_PRIMARY),
                (None, Some(g)) => (format!("{} (gear)", g.name), ui_theme::TEXT_MUTED),
                (None, None) => ("Empty".into(), ui_theme::TEXT_MUTED),
            };
            let picked = self.state.slot == slot;
            let mut on_row = target(slot_id(slot), "slots").click("Choose slot");
            if picked {
                on_row = on_row.first();
            }
            if stamp.is_some() {
                on_row = on_row.second("Clear style");
            }
            let mut row_cmd = to.spawn((
                Button,
                Action::Slot(slot),
                on_row,
                Node {
                    width: Val::Percent(100.0),
                    padding: UiRect::axes(self.px(8.0), self.px(5.0)),
                    border: UiRect::all(Val::Px(1.0)),
                    border_radius: ui_theme::radius(ui_theme::RADIUS_SM),
                    align_items: AlignItems::Center,
                    column_gap: self.px(6.0),
                    ..default()
                },
                BackgroundColor(if picked {
                    ui_theme::ROW_SELECTED_BG
                } else {
                    ui_theme::ROW_BG
                }),
                BorderColor::all(if picked {
                    ui_theme::BORDER_GOLD
                } else {
                    ui_theme::BORDER_SUBTLE
                }),
            ));
            if picked {
                row_cmd.insert((ui_theme::selected_row_gradient(), ui_theme::gold_glow()));
            }
            row_cmd.with_children(|r| {
                r.spawn(Node {
                    flex_direction: FlexDirection::Column,
                    flex_grow: 1.0,
                    flex_basis: Val::Px(0.0),
                    overflow: Overflow::clip(),
                    ..default()
                })
                .with_children(|t| {
                    self.text(t, SLOT_NAMES[slot], 11.0, ui_theme::TEXT_HEADER_CYAN);
                    self.text(t, name, 12.0, tone);
                });
                if slot < FIRST_WEAPON {
                    for tint in colours.tints[slot] {
                        if let Some(rgb) = tint_rgb(tint, self.styles) {
                            self.swatch(r, rgb, 14.0);
                        }
                    }
                }
                if stamp.is_some() {
                    self.button_styled(r, "x", Action::ClearSlot(slot), ButtonKind::Danger, true);
                }
            });
        }
    }

    fn swatch(&self, to: &mut Parent, rgb: [u8; 3], side: f32) {
        to.spawn((
            Node {
                width: self.px(side),
                height: self.px(side),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: ui_theme::radius(2.0),
                flex_shrink: 0.0,
                ..default()
            },
            BackgroundColor(colour(rgb)),
            BorderColor::all(ui_theme::BORDER_PANEL),
        ));
    }

    fn preview(&self, to: &mut Parent) {
        to.spawn((
            Viewport,
            Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                min_height: Val::Px(0.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(1.0)),
                border_radius: ui_theme::radius(ui_theme::RADIUS_MD),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(ui_theme::PANEL_BG),
            ui_theme::tile_backdrop_gradient(),
            BorderColor::all(ui_theme::BORDER_SUBTLE),
        ))
        .with_children(|v| {
            if let Some(room) = self.room
                && let Some(picture) = &room.picture
            {
                v.spawn((
                    MaterialNode(picture.clone()),
                    Node {
                        height: Val::Percent(100.0),
                        max_width: Val::Percent(100.0),
                        aspect_ratio: Some(room.width as f32 / room.height.max(1) as f32),
                        ..default()
                    },
                ));
            }
        });
        let drawn = self.room.is_some_and(|r| r.weapon_drawn);
        to.spawn(Node {
            justify_content: JustifyContent::Center,
            ..self.row(6.0)
        })
        .with_children(|r| {
            self.button_styled(r, "<", Action::Turn(-0.35), ButtonKind::Ghost, true);
            self.pill(r, "Draw Weapon", Action::Weapon, drawn);
            self.pill(
                r,
                "Hide Head Slot",
                Action::Helmet,
                self.inventory.hide_helmet,
            );
            self.button_styled(r, ">", Action::Turn(0.35), ButtonKind::Ghost, true);
        });
    }

    /// `< 2 / 14 >`.
    fn pages(&self, to: &mut Parent, page: usize, len: usize, per: usize, turn: fn(i32) -> Action) {
        let last = len.saturating_sub(1) / per;
        self.button_styled(to, "<", turn(-1), ButtonKind::Ghost, page > 0);
        self.text(
            to,
            format!("{} / {}", page + 1, last + 1),
            12.0,
            ui_theme::TEXT_COUNT,
        );
        self.button_styled(to, ">", turn(1), ButtonKind::Ghost, page < last);
    }

    fn looks(&self, to: &mut Parent) {
        let s = self.state;
        to.spawn(Node {
            justify_content: JustifyContent::SpaceBetween,
            ..self.row(8.0)
        })
        .with_children(|r| {
            self.text(
                r,
                format!("{} STYLES", SLOT_NAMES[s.slot].to_uppercase()),
                13.0,
                ui_theme::TEXT_HEADER_CYAN,
            );
            let (has, of) = s.counts;
            self.text(
                r,
                format!("Collected {has} of {of}"),
                12.0,
                ui_theme::TEXT_HEADER_GOLD,
            );
        });
        to.spawn(ui_theme::accent_divider_node(ui_theme::BORDER_PANEL));
        to.spawn(self.row(6.0)).with_children(|r| {
            self.text_box(r, Typing::Search, &s.search, "Search by name");
            self.pill(r, "Collected Only", Action::CollectedOnly, s.collected_only);
            self.pages(
                r,
                s.style_page,
                s.list.len(),
                STYLES_PER_PAGE,
                Action::StylePage,
            );
        });
        to.spawn(self.row(6.0)).with_children(|r| {
            for (label, origin) in [
                ("All", None),
                ("Loot", Some(Origin::Loot)),
                ("Cartel Market", Some(Origin::Cartel)),
                ("NPC", Some(Origin::Npc)),
            ] {
                self.pill(r, label, Action::From(origin), s.origin == origin);
            }
        });
        let shown = self.outfits.shown_stamps().and_then(|l| l[s.slot].clone());
        let shown_key = shown.as_ref().and_then(|stamp| {
            let slot_styles = self.styles?.wardrobe.styles_of(&stamp.record);
            let class = s.listed.as_ref().and_then(|l| l.class);
            slot_styles
                .into_iter()
                .find(|style| {
                    Origin::ALL.iter().any(|origin| {
                        style
                            .source_of(class, Some(*origin))
                            .is_some_and(|f| f.record == stamp.record)
                    })
                })
                .map(|style| style.key.as_str())
        });
        to.spawn((
            StyleGrid,
            Node {
                display: Display::Grid,
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                min_height: Val::Px(0.0),
                grid_template_columns: RepeatedGridTrack::flex(STYLE_COLUMNS as u16, 1.0),
                grid_template_rows: RepeatedGridTrack::flex(
                    (STYLES_PER_PAGE / STYLE_COLUMNS) as u16,
                    1.0,
                ),
                justify_items: JustifyItems::Center,
                align_items: AlignItems::Center,
                align_content: AlignContent::Center,
                column_gap: self.px(6.0),
                row_gap: self.px(6.0),
                overflow: Overflow::clip(),
                ..default()
            },
        ))
        .with_children(|grid| {
            let empty = if self.styles.is_none() {
                Some("Reading the styles...")
            } else if s.list.is_empty() {
                Some(match s.listed.as_ref() {
                    Some(l) if l.slot >= FIRST_WEAPON && l.weapon.is_none() => {
                        "Equip a weapon in this hand to change its look."
                    }
                    Some(l) if l.slot >= FIRST_WEAPON && l.origin.is_none() && s.counts.1 == 0 => {
                        "The look of this item cannot be changed."
                    }
                    _ => "No style matches.",
                })
            } else {
                None
            };
            if let Some(line) = empty {
                grid.spawn(Node {
                    grid_column: GridPlacement::span(STYLE_COLUMNS as u16),
                    ..default()
                })
                .with_children(|n| self.text(n, line, 13.0, ui_theme::TEXT_MUTED));
                return;
            }
            for (i, style, source) in self.page() {
                let has = self.all || self.collection.has(style);
                let on = shown_key == Some(style.key.as_str());
                let fade = if has { 1.0 } else { 0.3 };
                let mut tile_cmd = grid.spawn((
                    Button,
                    Action::Style(i),
                    target(TargetId::of("style", &style.key), "styles").click("Wear"),
                    Node {
                        aspect_ratio: Some(1.0),
                        height: Val::Percent(100.0),
                        max_width: Val::Percent(100.0),
                        min_width: Val::Px(0.0),
                        min_height: Val::Px(0.0),
                        border: UiRect::all(Val::Px(if on { 2.0 } else { 1.5 })),
                        border_radius: ui_theme::radius(ui_theme::RADIUS_MD),
                        overflow: Overflow::clip(),
                        ..default()
                    },
                    BackgroundColor(ui_theme::CARD_BG),
                    ui_theme::tile_backdrop_gradient(),
                    BorderColor::all(if on {
                        ui_theme::BORDER_GOLD
                    } else {
                        quality_colour(source.quality).with_alpha(fade)
                    }),
                ));
                if on {
                    tile_cmd.insert(ui_theme::gold_glow());
                }
                tile_cmd.with_children(|tile| {
                    if let Some(Some(image)) = s.icons.get(&source.icon) {
                        tile.spawn((
                            Node {
                                position_type: PositionType::Absolute,
                                left: Val::Px(0.0),
                                top: Val::Px(0.0),
                                width: Val::Percent(100.0),
                                height: Val::Percent(100.0),
                                ..default()
                            },
                            ImageNode::new(image.clone()).with_color(Color::WHITE.with_alpha(fade)),
                        ));
                    }
                    tile.spawn((Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(0.0),
                        top: Val::Px(0.0),
                        width: Val::Percent(100.0),
                        padding: UiRect::axes(self.px(5.0), self.px(3.0)),
                        overflow: Overflow::clip(),
                        ..default()
                    },))
                        .with_children(|hdr| {
                            hdr.spawn((
                                Text::new(source.name.to_uppercase()),
                                ui_theme::text_font(self.font.as_ref(), 9.5 * self.scale),
                                TextLayout::justify(Justify::Left),
                                TextColor(Color::srgba(0.86, 0.94, 1.0, fade)),
                                TextShadow {
                                    offset: Vec2::new(1.0, 1.0),
                                    color: Color::srgba(0.0, 0.0, 0.0, 0.95),
                                },
                                BoxShadow::new(
                                    Color::srgba(0.0, 0.0, 0.0, 0.45),
                                    Val::Px(0.0),
                                    Val::Px(0.0),
                                    Val::Px(0.0),
                                    Val::Px(8.0),
                                ),
                            ));
                        });
                });
            }
        });
    }

    fn colours(&self, to: &mut Parent) {
        to.spawn(ui_theme::divider_node());
        let s = self.state;
        if s.slot >= FIRST_WEAPON {
            self.text(
                to,
                "Weapons keep their own colors.",
                12.0,
                ui_theme::TEXT_MUTED,
            );
            return;
        }
        let colours = self.outfits.shown_colours();
        let tint = colours.tints[s.slot][s.half];
        let hues = self.styles.map_or(&[][..], |s| &s.hues);
        to.spawn(self.row(6.0)).with_children(|r| {
            for (half, label) in ["Primary", "Secondary"].into_iter().enumerate() {
                self.pill(r, label, Action::Half(half), s.half == half);
            }
            self.button_styled(
                r,
                "Original",
                Action::Original,
                if tint == Tint::Original {
                    ButtonKind::Primary
                } else {
                    ButtonKind::Secondary
                },
                true,
            );
            self.pill(r, "Match Chest", Action::MatchChest, colours.match_chest);
            self.pages(r, s.hue_page, hues.len(), HUES_PER_PAGE, Action::HuePage);
        });
        to.spawn(Node {
            display: Display::Grid,
            width: Val::Percent(100.0),
            grid_template_columns: RepeatedGridTrack::flex(22, 1.0),
            column_gap: self.px(3.0),
            row_gap: self.px(3.0),
            flex_shrink: 0.0,
            ..default()
        })
        .with_children(|grid| {
            for hue in hues
                .iter()
                .skip(s.hue_page * HUES_PER_PAGE)
                .take(HUES_PER_PAGE)
            {
                let on = tint == Tint::Palette(hue.id);
                grid.spawn((
                    Button,
                    Action::Hue(hue.id),
                    target(TargetId::of("hue", hue.id), "hues").click("Use color"),
                    Node {
                        height: self.px(19.0),
                        border: UiRect::all(Val::Px(if on { 2.0 } else { 1.0 })),
                        border_radius: ui_theme::radius(2.0),
                        ..default()
                    },
                    BackgroundColor(colour(hue.rgb)),
                    BorderColor::all(if on {
                        ui_theme::BORDER_GOLD
                    } else {
                        ui_theme::BORDER_SUBTLE
                    }),
                ));
            }
        });
        let rgb = hsv_to_rgb(s.mix);
        to.spawn(self.row(8.0)).with_children(|r| {
            r.spawn((
                MixSwatch,
                Node {
                    width: self.px(46.0),
                    height: self.px(46.0),
                    border: UiRect::all(Val::Px(1.0)),
                    border_radius: ui_theme::radius(ui_theme::RADIUS_SM),
                    flex_shrink: 0.0,
                    ..default()
                },
                BackgroundColor(colour(rgb)),
                BorderColor::all(ui_theme::BORDER_PANEL),
                ui_theme::card_shadow(),
            ));
            r.spawn(Node {
                flex_direction: FlexDirection::Column,
                flex_grow: 1.0,
                row_gap: self.px(4.0),
                ..default()
            })
            .with_children(|c| {
                for which in 0..3 {
                    self.slider(c, which);
                }
            });
            r.spawn(Node {
                flex_direction: FlexDirection::Column,
                width: self.px(120.0),
                flex_shrink: 0.0,
                ..default()
            })
            .with_children(|c| {
                c.spawn((MixText, self.words(hex(rgb), 13.0, ui_theme::TEXT_PRIMARY)));
                let line = match tint {
                    Tint::Original => "Original color".to_string(),
                    Tint::Custom(_) => "Custom color".to_string(),
                    Tint::Palette(id) => hues
                        .iter()
                        .find(|h| h.id == id)
                        .map(|h| hue_name(&h.name))
                        .unwrap_or_default(),
                };
                self.text(c, line, 11.0, ui_theme::TEXT_HEADER_CYAN);
            });
        });
    }

    fn slider(&self, to: &mut Parent, which: usize) {
        const STEPS: usize = 24;
        let label = ["Hue", "Saturation", "Brightness"][which];
        let mix = self.state.mix;
        let mut part = target(mix_id(which), "mix").adjust(Axis::Across);
        if which == 2 {
            // The footer's buttons are too far to the side for the search.
            part = part.neighbour(Dir::Down, Neighbour::To("discard".into()));
        }
        to.spawn(self.row(6.0)).with_children(|r| {
            r.spawn(Node {
                width: self.px(66.0),
                flex_shrink: 0.0,
                ..default()
            })
            .with_children(|l| self.text(l, label, 10.5, ui_theme::TEXT_COUNT));
            r.spawn((
                Interaction::default(),
                Slider(which),
                part,
                Node {
                    flex_grow: 1.0,
                    height: self.px(12.0),
                    border_radius: ui_theme::radius(2.0),
                    ..default()
                },
            ))
            .with_children(|track| {
                for step in 0..STEPS {
                    let at = (step as f32 + 0.5) / STEPS as f32;
                    let shade = match which {
                        0 => [at, 1.0, 1.0],
                        1 => [mix[0], at, mix[2].max(0.4)],
                        _ => [mix[0], mix[1], at],
                    };
                    track.spawn((
                        Node {
                            flex_grow: 1.0,
                            height: Val::Percent(100.0),
                            ..default()
                        },
                        BackgroundColor(colour(hsv_to_rgb(shade))),
                    ));
                }
                track.spawn((
                    Mark(which),
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Percent(mix[which] * 100.0),
                        top: self.px(-2.0),
                        width: self.px(4.0),
                        height: self.px(16.0),
                        margin: UiRect::left(self.px(-2.0)),
                        border: UiRect::all(Val::Px(1.0)),
                        border_radius: ui_theme::radius(1.0),
                        ..default()
                    },
                    BackgroundColor(Color::WHITE),
                    BorderColor::all(Color::BLACK),
                ));
            });
        });
    }

    fn footer(&self, root: &mut Parent) {
        let changed = self.outfits.pending.is_some();
        let locked = self.outfits.pending_locked();
        let poor = self.cost > self.credits;
        let (line, tone) = if locked {
            (
                "A style you are previewing is not collected.".into(),
                ui_theme::TEXT_DANGER,
            )
        } else if !changed {
            (
                "Colors are free. Each changed style costs credits.".into(),
                ui_theme::TEXT_MUTED,
            )
        } else {
            let cost = crate::taxi::credits_text(self.cost);
            (
                format!("Cost: {cost}"),
                if poor {
                    ui_theme::TEXT_DANGER
                } else {
                    ui_theme::TEXT_HEADER_GOLD
                },
            )
        };
        root.spawn(ui_theme::divider_node());
        root.spawn((
            Node {
                padding: UiRect::axes(self.px(14.0), self.px(8.0)),
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                flex_shrink: 0.0,
                ..default()
            },
            BackgroundColor(ui_theme::CARD_FOOTER_BG),
        ))
        .with_children(|foot| {
            let credits = crate::taxi::credits_text(self.credits);
            self.text(
                foot,
                format!("You have {credits}"),
                13.0,
                ui_theme::TEXT_HEADER_GOLD,
            );
            foot.spawn(self.row(8.0)).with_children(|r| {
                self.text(r, line, 13.0, tone);
                self.button_styled(
                    r,
                    "Discard",
                    Action::Discard,
                    ButtonKind::Secondary,
                    changed,
                );
                self.button_styled(
                    r,
                    "Apply",
                    Action::Apply,
                    ButtonKind::Primary,
                    changed && !locked && !poor,
                );
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use swtor_world::wardrobe::Wardrobe;

    #[test]
    fn a_mixed_colour_comes_back_from_the_sliders() {
        for rgb in [
            [0, 0, 0],
            [255, 255, 255],
            [255, 0, 0],
            [12, 200, 97],
            [90, 20, 240],
            [201, 200, 13],
        ] {
            assert_eq!(hsv_to_rgb(rgb_to_hsv(rgb)), rgb);
        }
    }

    #[test]
    fn pages_stop_at_the_ends() {
        assert_eq!(turned(0, -1, 50, 24), 0);
        assert_eq!(turned(1, 1, 50, 24), 2);
        assert_eq!(turned(2, 1, 50, 24), 2);
        assert_eq!(turned(5, 0, 0, 24), 0);
        assert_eq!(turned(0, 1, 48, 24), 1);
        assert_eq!(turned(1, 1, 48, 24), 1);
    }

    #[test]
    fn the_list_follows_the_slot_the_search_and_the_collection() {
        let text = "left_out\t0\n\
            style\t64\tchest:1\nfrom\t1\t2\t\t\titm.a\ti\tDark Robe\n\
            style\t64\tchest:2\nfrom\t2\t2\t\t\titm.b\ti\tLight Vest\nfrom\t9\t4\t\t\titm.mtx.b\ti\tMarket Vest\n\
            style\t1\tface:1\nfrom\t3\t2\t\t\titm.c\ti\tDark Hood\n\
            style\t128\tweapon:saber\nfrom\t4\t2\t\t\titm.lightsaber\ti\tLightsaber\n\
            style\t128\tweapon:rifle\nfrom\t5\t2\t\t\titm.rifle\ti\tRifle\nend\n";
        let styles = Styles {
            wardrobe: Wardrobe::from_text(text).unwrap(),
            hues: vec![],
        };
        let has = |s: &Style| s.key == "chest:2";
        let mut want = Listed {
            slot: 6,
            ..default()
        };
        assert_eq!(listed(&styles, &want, has), (vec![0, 1], (1, 2)));
        want.search = "ROBE dark".into();
        assert_eq!(listed(&styles, &want, has).0, vec![0]);
        want.search.clear();
        want.collected_only = true;
        assert_eq!(listed(&styles, &want, has).0, vec![1]);
        // Every appearance unlocked: all are listed, the count stays true.
        want.all = true;
        assert_eq!(listed(&styles, &want, has), (vec![0, 1], (1, 2)));
        // Only one origin's looks, under that origin's own item.
        want.origin = Some(Origin::Loot);
        assert_eq!(listed(&styles, &want, has), (vec![0, 1], (1, 2)));
        want.origin = Some(Origin::Cartel);
        assert_eq!(listed(&styles, &want, has), (vec![1], (1, 1)));
        want.search = "market".into();
        assert_eq!(listed(&styles, &want, has).0, vec![1]);
        want.search.clear();
        want.origin = Some(Origin::Npc);
        assert_eq!(listed(&styles, &want, has), (vec![], (0, 0)));
        want.origin = None;
        // A weapon's looks are those its kind can take.
        want.slot = 7;
        assert!(listed(&styles, &want, has).0.is_empty());
        want.weapon = Some(WeaponClass::Lightsaber);
        assert_eq!(listed(&styles, &want, has).0, vec![3]);
    }

    #[test]
    fn origin_filtering_sorts_by_the_selected_origins_item_name() {
        let text = "left_out\t0\n\
            style\t64\tchest:1\nfrom\t1\t2\t\t\titm.gen.a\ti\tAlpha Loot\nfrom\t2\t4\t\t\titm.mtx.z\ti\tZebra Market\n\
            style\t64\tchest:2\nfrom\t3\t2\t\t\titm.gen.z\ti\tZebra Loot\nfrom\t4\t4\t\t\titm.mercury.a\ti\tAlpha Market\n\
            style\t128\tweapon:rifle\nfrom\t5\t2\t\t\titm.npc.rifle.a\ti\tNPC Rifle\nend\n";
        let styles = Styles {
            wardrobe: Wardrobe::from_text(text).unwrap(),
            hues: vec![],
        };
        let mut want = Listed {
            slot: 6,
            ..default()
        };
        assert_eq!(listed(&styles, &want, |_| true), (vec![0, 1], (2, 2)));
        want.origin = Some(Origin::Loot);
        assert_eq!(listed(&styles, &want, |_| true), (vec![0, 1], (2, 2)));
        want.origin = Some(Origin::Cartel);
        assert_eq!(listed(&styles, &want, |_| true), (vec![1, 0], (2, 2)));
        want.origin = Some(Origin::Npc);
        assert_eq!(listed(&styles, &want, |_| true), (vec![], (0, 0)));

        want.slot = 7;
        want.weapon = Some(WeaponClass::BlasterRifle);
        assert_eq!(listed(&styles, &want, |_| true), (vec![2], (1, 1)));
    }

    #[test]
    fn the_bumpers_go_along_the_list_of_slots() {
        // The list shows the chest below the head.
        assert_eq!(slot_beside(0, 1), Some(6));
        assert_eq!(slot_beside(6, -1), Some(0));
        assert_eq!(slot_beside(0, -1), None);
        assert_eq!(slot_beside(8, 1), None);
    }

    #[test]
    fn the_dpad_reaches_every_part_of_the_window() {
        use super::super::window_frame::pad_tests::{assert_all_reached, laid_out};

        let mut text = "left_out\t0\n".to_string();
        for n in 1..=45 {
            text +=
                &format!("style\t64\tchest:{n}\nfrom\t{n}\t2\t\t\titm.robe_{n}\ti\tRobe {n:02}\n");
        }
        text += "end\n";
        let hues = (0..90)
            .map(|id| swtor_world::wardrobe::Hue {
                id,
                name: format!("garmenthue_{id}"),
                rgb: [id as u8; 3],
            })
            .collect();
        let styles = Styles {
            wardrobe: Wardrobe::from_text(&text).unwrap(),
            hues,
        };
        let mut outfits = Outfits::default();
        outfits.unlocked = outfits.unlocked.max(1);
        outfits.activate(1);
        outfits.set_style(
            6,
            Some(Stamp {
                record: "itm.robe_1".into(),
                name: "Robe 01".into(),
                icon: String::new(),
                quality: 2,
            }),
            false,
        );
        let inventory = PlayerInventory::default();
        let collection = Collection::default();
        // The chest with its colours, on the middle page of both lists where
        // there is one. A weapon has no colours.
        for (slot, page, typing) in [
            (6, 0, Typing::Nothing),
            (6, 1, Typing::Rename),
            (6, 2, Typing::Search),
            (7, 0, Typing::Nothing),
        ] {
            let want = Listed { slot, ..default() };
            let (list, counts) = listed(&styles, &want, |_| true);
            let state = WardrobeState {
                slot,
                style_page: page,
                hue_page: page.min(1),
                typing,
                list,
                counts,
                listed: Some(want),
                ..default()
            };
            let view = View {
                state: &state,
                styles: Some(&styles),
                collection: &collection,
                outfits: &outfits,
                inventory: &inventory,
                credits: 1_000_000,
                cost: 0,
                all: true,
                room: None,
                scale: 1.0,
                font: None,
            };
            let parts = laid_out(UVec2::new(1300, 740), |commands| {
                commands
                    .spawn(Node {
                        width: Val::Percent(100.0),
                        height: Val::Percent(100.0),
                        flex_direction: FlexDirection::Column,
                        overflow: Overflow::clip(),
                        ..default()
                    })
                    .with_children(|root| view.draw(root));
            });
            let name = format!("slot {slot}, page {page}");
            let start = assert_all_reached(&name, WARDROBE_ID, &parts);
            assert_eq!(start, Some(slot_id(slot)), "{name}");
        }
    }
}
