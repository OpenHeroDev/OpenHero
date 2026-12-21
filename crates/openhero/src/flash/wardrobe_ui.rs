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
use bevy::input::mouse::AccumulatedMouseScroll;
use bevy::prelude::*;
use bevy::ui::{ComputedNode, UiGlobalTransform};
use bevy::window::PrimaryWindow;
use swtor_world::wardrobe::{FIRST_WEAPON, Source, Style};

use super::outfitter::{OUTFIT_TO_GEAR, Outfits, Stamp, Tint, WeaponClass};
use super::wardrobe::{Collection, Styles};
use super::{GameUiFont, Overlay, inventory_ui::PlayerInventory};
use crate::portrait::VirtualRoomState;

/// The window's place on the screen, in fractions: left, top, right, bottom.
const PLACE: [f32; 4] = [0.08, 0.07, 0.92, 0.90];
/// The height the window is laid out for, in UI pixels.
const DESIGN_HEIGHT: f32 = 740.0;

const STYLE_COLUMNS: usize = 6;
const STYLES_PER_PAGE: usize = STYLE_COLUMNS * 4;
const HUES_PER_PAGE: usize = 66;
const LONGEST_TEXT: usize = 32;

const SLOT_NAMES: [&str; 9] = [
    "Head", "Hands", "Waist", "Legs", "Feet", "Wrists", "Chest", "Main Hand", "Off Hand",
];
/// The slots from the head down, as the list shows them.
const SLOT_ORDER: [usize; 9] = [0, 6, 5, 1, 2, 3, 4, 7, 8];

const PANEL: Color = Color::srgba(0.035, 0.095, 0.17, 0.92);
const BUTTON: Color = Color::srgba(0.07, 0.17, 0.28, 0.95);
const PICKED: Color = Color::srgba(0.14, 0.38, 0.56, 0.95);
const EDGE: Color = Color::srgba(0.20, 0.56, 0.82, 0.55);
const BRIGHT: Color = Color::srgb(0.95, 0.98, 1.0);
const SOFT: Color = Color::srgb(0.58, 0.80, 0.96);
const DIM: Color = Color::srgb(0.42, 0.54, 0.64);
const GOLD: Color = Color::srgb(0.95, 0.82, 0.35);
const RED: Color = Color::srgb(0.98, 0.45, 0.40);

/// Whether the window covers the point at these fractions of the screen.
pub(super) fn covers(x: f32, y: f32) -> bool {
    let [left, top, right, bottom] = PLACE;
    (left..=right).contains(&x) && (top..=bottom).contains(&y)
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
    Close,
    Slot(usize),
    ClearSlot(usize),
    Outfit(i32),
    ShowGear,
    Focus(Typing),
    CollectedOnly,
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

/// The looks `want` lists, in the wardrobe's order, and how many of the
/// slot's looks are collected and there are.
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
    let mut list = Vec::new();
    let mut counts = (0, 0);
    for (i, style) in styles.wardrobe.styles.iter().enumerate() {
        if !style.fits(want.slot) {
            continue;
        }
        let Some(source) = style.source_for(want.class) else {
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
            list.push(i as u32);
        }
    }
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

type Buttons<'w, 's> =
    Query<'w, 's, (&'static Interaction, &'static Action), Changed<Interaction>>;
type Marks<'w, 's> = Query<'w, 's, (&'static Mark, &'static mut Node), Without<Slider>>;

/// The window's own nodes, for the mouse and the sliders.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct Nodes<'w, 's> {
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
    mouse: Res<'w, ButtonInput<MouseButton>>,
    wheel: Res<'w, AccumulatedMouseScroll>,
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
) {
    let Some(mut overlay) = overlay else { return };
    let state = &mut *state;
    if overlay.wardrobe_open
        && (!overlay.shown
            || overlay.char_sheet_open
            || game.talk.is_some()
            || game.creating
            || crate::ccs::active()
            || crate::charselect::active())
    {
        overlay.wardrobe_open = false;
    }
    if !overlay.wardrobe_open {
        hands.typed.clear();
        if let Some(root) = state.root.take() {
            commands.entity(root).despawn();
            if outfits.pending.is_some() {
                outfits.discard();
            }
            // SWTOR's character sheet, opened over the window, has the
            // preview. OpenHero's own asks for it again, at its own size.
            if let Some(room) = room.as_deref_mut()
                && (!overlay.char_sheet_open || overlay.bevy_char_sheet_enabled)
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

    // --- What the player does ---
    let styles = facts.collection.styles.clone();
    let mut actions: Vec<Action> = nodes
        .buttons
        .iter()
        .filter(|(i, _)| **i == Interaction::Pressed)
        .map(|(_, a)| *a)
        .collect();
    let cursor = window.physical_cursor_position();
    let over = |(node, at): (&ComputedNode, &UiGlobalTransform)| {
        cursor.is_some_and(|c| node.contains_point(*at, c))
    };
    let over_viewport = nodes.viewport.single().is_ok_and(over);
    let over_grid = nodes.grid.single().is_ok_and(over);
    if hands.mouse.just_pressed(MouseButton::Left) {
        if over_viewport {
            state.turning = cursor;
        }
        // A click beside the text box leaves it.
        if !actions.iter().any(|a| matches!(a, Action::Focus(_))) {
            state.typing = Typing::Nothing;
        }
    }
    if !hands.mouse.pressed(MouseButton::Left) {
        state.turning = None;
    }
    let notches = hands.wheel.delta.y;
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
            Action::Close => overlay.wardrobe_open = false,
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
            Action::StylePage(by) => {
                state.style_page =
                    turned(state.style_page, by, state.list.len(), STYLES_PER_PAGE);
            }
            Action::Style(i) => {
                let Some(styles) = styles.as_deref() else { continue };
                let class = state.listed.as_ref().and_then(|l| l.class);
                if let Some(style) = styles.wardrobe.styles.get(i as usize)
                    && let Some(source) = style.source_for(class)
                {
                    let locked = !game.menu.gameplay.unlock_all_appearances
                        && !facts.collection.has(style);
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
    if hands.mouse.just_pressed(MouseButton::Left) {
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
        if !hands.mouse.pressed(MouseButton::Left) {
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
        if state.listed.as_ref().is_some_and(|l| l.search != want.search) {
            state.style_page = 0;
        }
        (state.list, state.counts) = listed(styles, &want, |s| facts.collection.has(s));
        state.listed = Some(want);
        state.style_page = turned(state.style_page, 0, state.list.len(), STYLES_PER_PAGE);
    }

    // --- Draw ---
    let height = window.height() / facts.ui_scale.0.max(0.1) * (PLACE[3] - PLACE[1]);
    let width = window.width() / facts.ui_scale.0.max(0.1) * (PLACE[2] - PLACE[0]);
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
                physical((PLACE[2] - PLACE[0]) * 0.33, window.physical_width()),
                physical((PLACE[3] - PLACE[1]) * 0.76, window.physical_height()),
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
        credits: facts.taxis.as_deref().map_or(0, crate::taxi::Taxis::credits),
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
        if !state.icons.contains_key(&icon) {
            let picture = load_icon(&install.0, &icon).map(|image| images.add(image));
            state.icons.insert(icon, picture);
        }
    }
    state.drawn = now;
    let view = View {
        state,
        styles: styles.as_deref(),
        collection: &facts.collection,
        outfits: &outfits,
        inventory: &inventory,
        credits: facts.taxis.as_deref().map_or(0, crate::taxi::Taxis::credits),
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

fn load_icon(install: &tor_vfs::Install, icon: &str) -> Option<Image> {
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
    let [left, top, right, bottom] = PLACE.map(|f| f * 100.0);
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(left),
                top: Val::Percent(top),
                width: Val::Percent(right - left),
                height: Val::Percent(bottom - top),
                flex_direction: FlexDirection::Column,
                border: UiRect::all(Val::Px(1.0)),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(Color::srgb(0.025, 0.075, 0.135)),
            BorderColor::all(Color::srgba(0.18, 0.58, 0.85, 0.7)),
            GlobalZIndex(21),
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
        (s.slot, s.half, s.style_page, s.hue_page, s.collected_only).hash(&mut h);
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
                Some((*i, style, style.source_for(class)?))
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
        let mut font = TextFont {
            font_size: FontSize::Px(size * self.scale),
            ..default()
        };
        if let Some(handle) = &self.font {
            font.font = FontSource::Handle(handle.clone());
        }
        (Text::new(text), font, TextColor(tone))
    }

    fn row(&self, gap: f32) -> Node {
        Node {
            align_items: AlignItems::Center,
            column_gap: self.px(gap),
            flex_shrink: 0.0,
            ..default()
        }
    }

    fn button(&self, to: &mut Parent, label: &str, action: Action, picked: bool) {
        self.button_if(to, label, action, picked, true);
    }

    /// A button; one that cannot be used now is dim and does nothing.
    fn button_if(&self, to: &mut Parent, label: &str, action: Action, picked: bool, on: bool) {
        let mut made = to.spawn((
            Node {
                padding: UiRect::axes(self.px(9.0), self.px(4.0)),
                border: UiRect::all(Val::Px(1.0)),
                justify_content: JustifyContent::Center,
                flex_shrink: 0.0,
                ..default()
            },
            BackgroundColor(if picked { PICKED } else { BUTTON }),
            BorderColor::all(if on { EDGE } else { EDGE.with_alpha(0.2) }),
        ));
        if on {
            made.insert((Button, action));
        }
        made.with_children(|b| {
            self.text(b, label, 12.0, if on { BRIGHT } else { DIM });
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
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(PANEL),
            BorderColor::all(EDGE),
        )
    }

    fn draw(&self, root: &mut Parent) {
        root.spawn((
            Node {
                padding: UiRect::axes(self.px(14.0), self.px(8.0)),
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                flex_shrink: 0.0,
                ..default()
            },
            BackgroundColor(Color::srgba(0.05, 0.13, 0.22, 0.95)),
        ))
        .with_children(|head| {
            self.text(head, "WARDROBE", 20.0, BRIGHT);
            self.button(head, "Close", Action::Close, false);
        });
        root.spawn(Node {
            flex_grow: 1.0,
            // The columns take what is left, not what their content asks.
            min_height: Val::Px(0.0),
            column_gap: self.px(8.0),
            padding: UiRect::all(self.px(8.0)),
            ..default()
        })
        .with_children(|body| {
            body.spawn(self.panel(25.0)).with_children(|c| self.slots(c));
            body.spawn(self.panel(33.0)).with_children(|c| self.preview(c));
            body.spawn(self.panel(42.0)).with_children(|c| {
                self.looks(c);
                self.colours(c);
            });
        });
        self.footer(root);
    }

    fn text_box(&self, to: &mut Parent, typing: Typing, text: &str, hint: &str) {
        let on = self.state.typing == typing;
        to.spawn((
            Button,
            Action::Focus(typing),
            Node {
                flex_grow: 1.0,
                min_width: self.px(120.0),
                padding: UiRect::axes(self.px(8.0), self.px(4.0)),
                border: UiRect::all(Val::Px(1.0)),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(Color::srgba(0.01, 0.03, 0.06, 0.95)),
            BorderColor::all(if on { GOLD } else { EDGE }),
        ))
        .with_children(|b| {
            if on {
                self.text(b, format!("{text}|"), 12.0, BRIGHT);
            } else if text.is_empty() {
                self.text(b, hint, 12.0, DIM);
            } else {
                self.text(b, text, 12.0, BRIGHT);
            }
        });
    }

    fn slots(&self, to: &mut Parent) {
        let active = self.outfits.active;
        self.text(to, "OUTFIT", 13.0, SOFT);
        to.spawn(self.row(6.0)).with_children(|r| {
            self.button(r, "<", Action::Outfit(-1), false);
            if self.state.typing == Typing::Rename {
                self.text_box(r, Typing::Rename, &self.state.rename, "");
            } else {
                r.spawn(Node {
                    flex_grow: 1.0,
                    justify_content: JustifyContent::Center,
                    overflow: Overflow::clip(),
                    ..default()
                })
                .with_children(|n| self.text(n, outfit_name(self.outfits), 14.0, GOLD));
            }
            self.button(r, ">", Action::Outfit(1), false);
        });
        to.spawn(self.row(6.0)).with_children(|r| {
            self.button_if(
                r,
                "Rename",
                Action::Focus(Typing::Rename),
                self.state.typing == Typing::Rename,
                active != 0,
            );
            self.button(r, "Show Gear", Action::ShowGear, active == 0);
        });
        let look = self.outfits.shown_look();
        let colours = self.outfits.shown_colours();
        for slot in SLOT_ORDER {
            let stamp = look.as_ref().and_then(|l| l.stamps[slot].as_ref());
            let locked = look.as_ref().is_some_and(|l| l.locked[slot]);
            let gear = self.inventory.equipped[OUTFIT_TO_GEAR[slot] as usize - 1].as_ref();
            let (name, tone) = match (stamp, gear) {
                (Some(s), _) if locked => (format!("{} (not collected)", s.name), RED),
                (Some(s), _) => (s.name.clone(), BRIGHT),
                (None, Some(g)) => (format!("{} (gear)", g.name), DIM),
                (None, None) => ("Empty".into(), DIM),
            };
            let picked = self.state.slot == slot;
            to.spawn((
                Button,
                Action::Slot(slot),
                Node {
                    width: Val::Percent(100.0),
                    padding: UiRect::axes(self.px(8.0), self.px(5.0)),
                    border: UiRect::all(Val::Px(1.0)),
                    align_items: AlignItems::Center,
                    column_gap: self.px(6.0),
                    ..default()
                },
                BackgroundColor(if picked { PICKED } else { BUTTON }),
                BorderColor::all(if picked { GOLD } else { EDGE.with_alpha(0.3) }),
            ))
            .with_children(|r| {
                r.spawn(Node {
                    flex_direction: FlexDirection::Column,
                    flex_grow: 1.0,
                    flex_basis: Val::Px(0.0),
                    overflow: Overflow::clip(),
                    ..default()
                })
                .with_children(|t| {
                    self.text(t, SLOT_NAMES[slot], 11.0, SOFT);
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
                    self.button(r, "x", Action::ClearSlot(slot), false);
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
                flex_shrink: 0.0,
                ..default()
            },
            BackgroundColor(colour(rgb)),
            BorderColor::all(EDGE),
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
                overflow: Overflow::clip(),
                ..default()
            },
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
            self.button(r, "<", Action::Turn(-0.35), false);
            self.button(r, "Draw Weapon", Action::Weapon, drawn);
            self.button(r, "Hide Head Slot", Action::Helmet, self.inventory.hide_helmet);
            self.button(r, ">", Action::Turn(0.35), false);
        });
    }

    /// `< 2 / 14 >`.
    fn pages(&self, to: &mut Parent, page: usize, len: usize, per: usize, turn: fn(i32) -> Action) {
        let last = len.saturating_sub(1) / per;
        self.button_if(to, "<", turn(-1), false, page > 0);
        self.text(to, format!("{} / {}", page + 1, last + 1), 12.0, SOFT);
        self.button_if(to, ">", turn(1), false, page < last);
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
                SOFT,
            );
            let (has, of) = s.counts;
            self.text(r, format!("Collected {has} of {of}"), 12.0, GOLD);
        });
        to.spawn(self.row(6.0)).with_children(|r| {
            self.text_box(r, Typing::Search, &s.search, "Search by name");
            self.button(r, "Collected Only", Action::CollectedOnly, s.collected_only);
            self.pages(r, s.style_page, s.list.len(), STYLES_PER_PAGE, Action::StylePage);
        });
        let shown = self.outfits.shown_stamps().and_then(|l| l[s.slot].clone());
        let shown_key = shown.as_ref().and_then(|stamp| {
            let slot_styles = self.styles?.wardrobe.styles_of(&stamp.record);
            let class = s.listed.as_ref().and_then(|l| l.class);
            slot_styles
                .into_iter()
                .find(|style| style.source_for(class).is_some_and(|f| f.record == stamp.record))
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
                column_gap: self.px(5.0),
                row_gap: self.px(5.0),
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
                    Some(l) if l.slot >= FIRST_WEAPON && s.counts.1 == 0 => {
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
                .with_children(|n| self.text(n, line, 13.0, DIM));
                return;
            }
            for (i, style, source) in self.page() {
                let has = self.all || self.collection.has(style);
                let on = shown_key == Some(style.key.as_str());
                let fade = if has { 1.0 } else { 0.3 };
                grid.spawn((
                    Button,
                    Action::Style(i),
                    Node {
                        flex_direction: FlexDirection::Column,
                        align_items: AlignItems::Center,
                        min_width: Val::Px(0.0),
                        min_height: Val::Px(0.0),
                        padding: UiRect::all(self.px(3.0)),
                        border: UiRect::all(Val::Px(if on { 2.0 } else { 1.0 })),
                        row_gap: self.px(2.0),
                        overflow: Overflow::clip(),
                        ..default()
                    },
                    BackgroundColor(if on { PICKED } else { BUTTON }),
                    BorderColor::all(if on {
                        GOLD
                    } else {
                        quality_colour(source.quality).with_alpha(fade)
                    }),
                ))
                .with_children(|tile| {
                    let mut icon = tile.spawn(Node {
                        width: self.px(36.0),
                        height: self.px(36.0),
                        flex_shrink: 0.0,
                        ..default()
                    });
                    if let Some(Some(image)) = s.icons.get(&source.icon) {
                        icon.insert(
                            ImageNode::new(image.clone()).with_color(Color::WHITE.with_alpha(fade)),
                        );
                    }
                    self.text(
                        tile,
                        source.name.clone(),
                        9.5,
                        if has { BRIGHT } else { DIM },
                    );
                });
            }
        });
    }

    fn colours(&self, to: &mut Parent) {
        let s = self.state;
        if s.slot >= FIRST_WEAPON {
            self.text(to, "Weapons keep their own colors.", 12.0, DIM);
            return;
        }
        let colours = self.outfits.shown_colours();
        let tint = colours.tints[s.slot][s.half];
        let hues = self.styles.map_or(&[][..], |s| &s.hues);
        to.spawn(self.row(6.0)).with_children(|r| {
            for (half, label) in ["Primary", "Secondary"].into_iter().enumerate() {
                self.button(r, label, Action::Half(half), s.half == half);
            }
            self.button(r, "Original", Action::Original, tint == Tint::Original);
            self.button(r, "Match Chest", Action::MatchChest, colours.match_chest);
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
            for hue in hues.iter().skip(s.hue_page * HUES_PER_PAGE).take(HUES_PER_PAGE) {
                let on = tint == Tint::Palette(hue.id);
                grid.spawn((
                    Button,
                    Action::Hue(hue.id),
                    Node {
                        height: self.px(19.0),
                        border: UiRect::all(Val::Px(if on { 2.0 } else { 1.0 })),
                        ..default()
                    },
                    BackgroundColor(colour(hue.rgb)),
                    BorderColor::all(if on { GOLD } else { EDGE.with_alpha(0.3) }),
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
                    flex_shrink: 0.0,
                    ..default()
                },
                BackgroundColor(colour(rgb)),
                BorderColor::all(EDGE),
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
                c.spawn((MixText, self.words(hex(rgb), 13.0, BRIGHT)));
                let line = match tint {
                    Tint::Original => "Original color".to_string(),
                    Tint::Custom(_) => "Custom color".to_string(),
                    Tint::Palette(id) => hues
                        .iter()
                        .find(|h| h.id == id)
                        .map(|h| hue_name(&h.name))
                        .unwrap_or_default(),
                };
                self.text(c, line, 11.0, SOFT);
            });
        });
    }

    fn slider(&self, to: &mut Parent, which: usize) {
        const STEPS: usize = 24;
        let label = ["Hue", "Saturation", "Brightness"][which];
        let mix = self.state.mix;
        to.spawn(self.row(6.0)).with_children(|r| {
            r.spawn(Node {
                width: self.px(66.0),
                flex_shrink: 0.0,
                ..default()
            })
            .with_children(|l| self.text(l, label, 10.5, SOFT));
            r.spawn((
                Interaction::default(),
                Slider(which),
                Node {
                    flex_grow: 1.0,
                    height: self.px(12.0),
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
            ("A style you are previewing is not collected.".into(), RED)
        } else if !changed {
            ("Colors are free. Each changed style costs credits.".into(), DIM)
        } else {
            let cost = crate::taxi::credits_text(self.cost);
            (
                format!("Cost: {cost}"),
                if poor { RED } else { GOLD },
            )
        };
        root.spawn((
            Node {
                padding: UiRect::axes(self.px(14.0), self.px(8.0)),
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                flex_shrink: 0.0,
                ..default()
            },
            BackgroundColor(Color::srgba(0.05, 0.13, 0.22, 0.95)),
        ))
        .with_children(|foot| {
            let credits = crate::taxi::credits_text(self.credits);
            self.text(foot, format!("You have {credits}"), 13.0, GOLD);
            foot.spawn(self.row(8.0)).with_children(|r| {
                self.text(r, line, 13.0, tone);
                self.button_if(r, "Discard", Action::Discard, false, changed);
                self.button_if(r, "Apply", Action::Apply, true, changed && !locked && !poor);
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
            style\t64\tchest:2\nfrom\t2\t2\t\t\titm.b\ti\tLight Vest\n\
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
        // A weapon's looks are those its kind can take.
        want.slot = 7;
        assert!(listed(&styles, &want, has).0.is_empty());
        want.weapon = Some(WeaponClass::Lightsaber);
        assert_eq!(listed(&styles, &want, has).0, vec![3]);
    }
}
