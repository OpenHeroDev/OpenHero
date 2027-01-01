//! The ability wheel's list, drawing and use. While the wheel's key is held, a
//! ring of the player's abilities and usable items stands in the middle of the
//! screen.
//!
//! `play::wheel` decides where everything stands and what the pointer lights.
//! The input code opens the wheel, moves the pointer and lets go. This file
//! fills the wheel when it opens, draws it, and uses what the player let go
//! on. An ability is used as a quickbar press is (`combat_input::press`), and
//! an item as a click in the bag is (`commands::USE_LINED_UP_ITEM`).
//!
//! The ring of windows (`menu_focus::ring`) is drawn here too, with
//! [`names_view`] and [`Picture`]. So is the wheel's edit mode
//! (`menu_focus::wheel_edit`), with [`edit_view`].
//!
//! [`places`] decides what stands in each place. The quick keys use the same
//! places while the wheel is turned on, also when it is closed.

use std::borrow::Cow;
use std::cmp::Reverse;

use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use input::PadButton;
use input::options::{ActionBarStyle, CombatStyle};
use play::bar::BarSlot;
use play::queue::Press;
use play::wheel::{ENTRY_SIZE, LIT_SCALE, Place, Ring};
use play::{AbilityId, Aim, EntityId};
use sim::Refusal;
use sim::consumables::ConsumableKind;
use sim::demo::PLAYER;
use viewer::tune::Tunable as _;
use viewer::wheel_places::WheelSlot;
use viewer_combat::combat_input;

use super::inventory_ui::{PlayerInventory, UseItemOutcome};
use super::kit::{Paint, Parent};
use super::tactical_picker::{Item, is_on, is_toggle, usable_items};
pub(crate) use super::tactical_ui::Icons;
use super::tactical_ui::{self, Point};
use super::{GameUiFont, Overlay, ui_theme};
use crate::menu_focus::symbols::{self, Family, Symbol};
use crate::menu_focus::{MenuFocusSettings, wheel_edit};

/// Design units in the screen's height, which is the wheel's unit of length.
const TALL: f32 = 1080.0;
/// How far outside the ring anything reaches: the rim's items, and the pointer
/// just past them.
const REACH: f32 = 0.15;
/// The least room between the wheel and the screen's edge, in pixels.
const MARGIN: f32 = 4.0;
/// The most frames that stand behind a kind with several items.
const STACKED: usize = 2;
/// How far each of them stands out from the one before, as a share of the
/// entry's side.
const STACK_STEP: f32 = 0.16;
/// The largest radius of the dark disc behind the name, in design units.
const DISC: f32 = 130.0;
/// The pointer dot's side, in design units.
const DOT: f32 = 11.0;
/// Over SWTOR's interface and the tactical style's cards. The lowest window
/// frame is at 9.
const LAYER: i32 = 8;

/// The kinds of item, in the order they follow the abilities.
const KINDS: [ConsumableKind; 3] = [
    ConsumableKind::Medpac,
    ConsumableKind::Stim,
    ConsumableKind::Adrenal,
];

#[derive(Component)]
pub(crate) struct Root;

/// The dot that shows where the player points.
#[derive(Component)]
pub(crate) struct Dot;

/// The dots of all rings on the screen, each with the ring it is in.
pub(crate) type Dots<'w, 's> = Query<'w, 's, (&'static ChildOf, &'static mut Node), With<Dot>>;

/// One entry of the ring.
#[derive(Debug, Clone, PartialEq)]
enum Entry {
    Ability(AbilityId),
    /// The different items of one kind, best first.
    Items(ConsumableKind, Vec<Item>),
}

impl Entry {
    /// What it is among the wheel's places.
    fn slot(&self) -> WheelSlot {
        match self {
            Entry::Ability(id) => WheelSlot::Ability(*id),
            Entry::Items(kind, _) => WheelSlot::Items(*kind),
        }
    }
}

/// What the wheel holds. It stays as it was when the wheel opened, and only
/// the item counts change.
#[derive(Debug, Clone, PartialEq)]
struct List {
    /// How many entries each group has.
    groups: Vec<usize>,
    entries: Vec<Entry>,
}

/// Whether an entry can be used now.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct State {
    /// Seconds until it is ready.
    cooldown: Option<u64>,
    /// Why it cannot be used, for any other reason.
    why: Option<&'static str>,
}

impl State {
    fn dim(self) -> bool {
        self.cooldown.is_some() || self.why.is_some()
    }
}

/// What one square shows.
#[derive(Debug, Clone, PartialEq)]
struct Face {
    name: String,
    icon: Option<Handle<Image>>,
    /// Of items, how many there are.
    count: Option<u32>,
    /// Whether it is a toggle that is on.
    on: bool,
    state: State,
    /// How many frames stand behind it.
    behind: usize,
    /// What the middle of the wheel says under its name, when nothing keeps it
    /// from being used.
    note: Option<Cow<'static, str>>,
    /// What stands beside it in the edit mode.
    tag: Option<Tag>,
    /// The player picked it up in the edit mode.
    carried: bool,
    /// How large its name is without an icon, as a share of the usual size.
    words: f32,
}

/// How the wheel shows a quick key: the gamepad buttons that it has, or else its
/// number.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Tag {
    Buttons(Family, Buttons),
    Number(usize),
}

/// Gamepad buttons that belong together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Buttons {
    /// All but the last one have to be down before that one is pressed.
    pub names: Vec<PadButton>,
    /// The last one has to be held, because a tap of it does something else.
    pub hold: bool,
}

/// What the middle of the wheel says, from top to bottom.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Middle {
    pub name: Option<String>,
    pub quick: Option<Tag>,
    pub note: Option<String>,
    /// The note is a warning.
    pub warns: bool,
}

/// A question over the middle of the wheel.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Question {
    pub title: String,
    pub text: String,
    /// The answers, each with its gamepad button. A line without one only says
    /// why an answer is missing.
    pub answers: Vec<(Option<Symbol>, String)>,
    /// Whose buttons are drawn.
    pub family: Family,
}

/// The wheel as the player rearranges it.
pub(crate) struct Edit<'a> {
    /// What stands in each place.
    pub order: &'a [WheelSlot],
    /// The place whose entry the player picked up.
    pub carried: Option<usize>,
    /// What stands beside each place.
    pub tags: &'a [Option<Tag>],
    /// What the middle shows for the lit place under its name.
    pub quick: Option<Tag>,
    pub note: String,
    /// What the middle says while no place is lit.
    pub idle: Middle,
    pub question: Option<Question>,
}

/// Everything one drawing shows except the pointer, which moves in place.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct View {
    screen: Vec2,
    /// How many pixels the wheel's unit of length is.
    unit: f32,
    ring: Ring,
    /// One for each of `ring.entries`.
    entries: Vec<Face>,
    /// One for each of `ring.rim`.
    rim: Vec<Face>,
    /// What the middle says while nothing is lit.
    idle: Option<Middle>,
    /// The quick key of the lit entry. The middle shows it under the name.
    quick: Option<Tag>,
    question: Option<Question>,
}

/// A ring on the screen.
#[derive(Default)]
pub(crate) struct Picture {
    view: Option<View>,
    root: Option<Entity>,
    pointer: [f32; 2],
}

impl Picture {
    /// Draws the ring again if something other than the pointer has changed.
    /// The pointer moves in place. `fonts` are the interface's font and its
    /// bold one.
    pub(crate) fn show(
        &mut self,
        commands: &mut Commands,
        [font, bold]: [Option<Handle<Font>>; 2],
        view: View,
        pointer: [f32; 2],
        dots: &mut Dots,
    ) {
        let paint = Paint {
            scale: view.unit / TALL,
            font,
            bold,
            ..default()
        };
        if self.root.is_none() || self.view.as_ref() != Some(&view) {
            if let Some(root) = self.root.take() {
                commands.entity(root).despawn();
            }
            self.root = Some(draw(commands, &paint, &view, pointer));
            self.view = Some(view);
        } else if self.pointer != pointer {
            let place = dot_node(&paint, &view, pointer);
            for (parent, mut node) in dots {
                if Some(parent.parent()) == self.root {
                    (node.left, node.top) = (place.left, place.top);
                    node.display = place.display;
                }
            }
        }
        self.pointer = pointer;
    }

    pub(crate) fn hide(&mut self, commands: &mut Commands) {
        if let Some(root) = self.root.take() {
            commands.entity(root).despawn();
        }
        self.view = None;
    }
}

/// A ring whose entries are only names, each with a note for the middle of the
/// ring. `scale` is 1 for the ability wheel's own size.
pub(crate) fn names_view(
    screen: Vec2,
    scale: f32,
    ring: Ring,
    names: &[(&str, Option<&'static str>)],
) -> View {
    let entries = ring.entries.iter().map(|place| {
        let (name, note) = names[place.index];
        Face {
            name: name.to_string(),
            icon: None,
            count: None,
            on: false,
            state: State::default(),
            behind: 0,
            note: note.map(Cow::from),
            tag: None,
            carried: false,
            // The names of windows are long words that must fit into one line.
            words: 0.78,
        }
    });
    View {
        screen,
        unit: unit_of(screen, scale, ring.radius),
        entries: entries.collect(),
        rim: vec![],
        idle: None,
        quick: None,
        question: None,
        ring,
    }
}

/// The wheel while the player rearranges it. Nothing is dim, because nothing is
/// used here.
pub(crate) fn edit_view(
    g: &crate::Game,
    inventory: Option<&PlayerInventory>,
    screen: Vec2,
    ring: Ring,
    edit: &Edit,
    mut icon: impl FnMut(&str) -> Option<Handle<Image>>,
) -> View {
    let entries = ring.entries.iter().map(|place| {
        let (name, icon, count) = match edit.order[place.index] {
            WheelSlot::Ability(id) => {
                let text = crate::armory::effect_text(id);
                (text.name.to_string(), icon(&text.icon), None)
            }
            WheelSlot::Items(kind) => {
                let items = items_of(g, inventory, kind);
                match items.first() {
                    Some(best) => (best.name.clone(), icon(&best.icon), Some(total(&items))),
                    None => (kind_name(kind).to_string(), None, None),
                }
            }
        };
        Face {
            name,
            icon,
            count,
            on: false,
            state: State::default(),
            behind: 0,
            note: place.lit.then(|| edit.note.clone().into()),
            tag: edit.tags.get(place.index).cloned().flatten(),
            carried: edit.carried == Some(place.index),
            words: 1.0,
        }
    });
    View {
        screen,
        unit: unit_of(screen, g.menu.hud_scale_value(), ring.radius),
        entries: entries.collect(),
        rim: vec![],
        idle: Some(edit.idle.clone()),
        quick: edit.quick.clone(),
        question: edit.question.clone(),
        ring,
    }
}

/// The name of a place for items while the bag has none of them.
fn kind_name(kind: ConsumableKind) -> &'static str {
    match kind {
        ConsumableKind::Medpac => "Medpacs",
        ConsumableKind::Stim => "Stims",
        ConsumableKind::Adrenal => "Adrenals",
    }
}

/// How far a ring of this radius reaches from the middle of the screen, in the
/// units of `screen`.
pub(crate) fn reach_of(screen: Vec2, scale: f32, radius: f32) -> f32 {
    unit_of(screen, scale, radius) * (radius + REACH)
}

#[derive(Default)]
pub(super) struct Drawn {
    list: Option<List>,
    /// The last known state of each entry. The global cooldown and a cast
    /// hide the others, and the entry keeps its look meanwhile.
    states: Vec<State>,
    picture: Picture,
    icons: Icons,
}

/// Whether the ability is one that is never used, by the rule the quickbar
/// marks its passives with (`hud_bridge::flash_feed`).
fn is_passive(d: &sim::AbilityDef) -> bool {
    d.activation.is_none()
        && d.cost == 0
        && d.damage == 0
        && d.heal.is_none()
        && d.cooldown == 0
        && d.deeds.is_empty()
        && !d.on_gcd
}

/// The abilities on the action style's front and back bars, while the player
/// uses those. The game never puts an umbrella slot on them.
fn dual_bars(g: &crate::Game) -> Vec<AbilityId> {
    let used = combat_input::action_camera(g)
        && g.menu.gameplay.action_bar_style == ActionBarStyle::EsoDual5Plus1;
    let slots = g.action_bars.slots.iter().filter(|_| used);
    slots
        .filter_map(|slot| match slot {
            BarSlot::Ability(id) => Some(*id),
            BarSlot::Empty | BarSlot::Umbrella(_) => None,
        })
        .collect()
}

/// Whether the ability is a toggle that is on.
fn is_toggle_on(g: &crate::Game, id: AbilityId) -> bool {
    g.world.ability(id).is_some_and(is_toggle) && is_on(g, id)
}

/// How good an item is, to be compared with others of its kind. The strength
/// it would have for this character counts first, then its rating and quality.
/// Of two equal medpacs, the one that is not used up is better.
fn worth(g: &crate::Game, inventory: &PlayerInventory, id: u32) -> (i64, u32, u32, bool) {
    let level = g.world.unit(PLAYER).map_or(1, |u| u.level.max(1));
    let cap = g.area_level_cap.filter(|cap| *cap < g.player_level);
    let (strength, stays) = match inventory.peek_consumable(id, level, cap) {
        Some(UseItemOutcome::ConsumedMedpac { spec, .. }) => {
            let ticks = (spec.hot_duration_ms / spec.hot_tick_ms.max(1)) as i64;
            (spec.flat_heal + spec.hot_per_tick * ticks, spec.reusable)
        }
        Some(
            UseItemOutcome::ConsumedStim { level, .. }
            | UseItemOutcome::ConsumedAdrenal { level, .. },
        ) => (i64::from(level), false),
        _ => (0, false),
    };
    let item = inventory.bag.iter().flatten().find(|i| i.id == id);
    let (rating, quality) = item.map_or((0, 0), |i| (i.item_rating, i.quality));
    (strength, rating, quality, stays)
}

/// What stands in each place of the wheel, and how many places each group has.
/// A player who rearranged the wheel has one group in their own order.
///
/// The wheel's own order is the hotbar's abilities in the bar's order, the
/// kinds of item, the toggles that are not on the hotbar, and the other
/// abilities the character can use. The items and toggles are the ones on the
/// tactical style's cards. An empty place on the hotbar leaves no gap. The
/// other abilities come last, because a long ring shows only its start.
///
/// A kind of item has its place also while the bag has none of it, so that the
/// numbers of the places after it stay the same.
pub(crate) fn places(g: &crate::Game) -> (Vec<usize>, Vec<WheelSlot>) {
    let mut abilities: Vec<AbilityId> = Vec::new();
    let mut toggles: Vec<AbilityId> = Vec::new();
    let mut others: Vec<AbilityId> = Vec::new();
    for id in [dual_bars(g), g.bar.clone()].concat() {
        // A toggle can look like a passive, but the player does use it.
        let used = |d| is_toggle(d) || !is_passive(d);
        if g.world.ability(id).is_some_and(used) && !abilities.contains(&id) {
            abilities.push(id);
        }
    }
    for id in [vec![g.basic], g.known.clone()].concat() {
        let Some(def) = g.world.ability(id).filter(|_| !abilities.contains(&id)) else {
            continue;
        };
        if is_toggle(def) {
            if !toggles.contains(&id) {
                toggles.push(id);
            }
        } else if !is_passive(def) && !others.contains(&id) {
            others.push(id);
        }
    }
    let groups = vec![abilities.len(), KINDS.len(), toggles.len(), others.len()];
    let on_bar = abilities.into_iter().map(WheelSlot::Ability);
    let rest = toggles.into_iter().chain(others).map(WheelSlot::Ability);
    let own: Vec<WheelSlot> = on_bar
        .chain(KINDS.map(WheelSlot::Items))
        .chain(rest)
        .collect();
    let layout = &g.wheel_places.layout;
    if layout.is_empty() {
        return (groups, own);
    }
    let places = play::bar::arrange(layout, &own);
    (vec![places.len()], places)
}

/// The items of a kind in the bag, best first.
fn items_of(
    g: &crate::Game,
    inventory: Option<&PlayerInventory>,
    kind: ConsumableKind,
) -> Vec<Item> {
    let Some(inventory) = inventory else {
        return vec![];
    };
    let mut items = usable_items(inventory);
    items.retain(|i| ConsumableKind::of(i.record.as_deref(), &i.name) == Some(kind));
    items.sort_by_cached_key(|i| Reverse(worth(g, inventory, i.id)));
    items
}

impl List {
    /// The places of the wheel ([`places`]) without the kinds of item that the
    /// bag has none of.
    fn new(g: &crate::Game, inventory: Option<&PlayerInventory>) -> Self {
        let (mut groups, places) = places(g);
        let mut entries = Vec::with_capacity(places.len());
        let mut places = places.into_iter();
        for group in &mut groups {
            let before = entries.len();
            entries.extend(
                places
                    .by_ref()
                    .take(*group)
                    .filter_map(|place| match place {
                        WheelSlot::Ability(id) => Some(Entry::Ability(id)),
                        WheelSlot::Items(kind) => {
                            let items = items_of(g, inventory, kind);
                            (!items.is_empty()).then_some(Entry::Items(kind, items))
                        }
                    }),
            );
            *group = entries.len() - before;
        }
        List { groups, entries }
    }

    /// How many items each entry holds.
    fn rims(&self) -> Vec<usize> {
        self.entries
            .iter()
            .map(|e| match e {
                Entry::Ability(_) => 0,
                Entry::Items(_, items) => items.len(),
            })
            .collect()
    }

    /// Counts the items again. One that ran out stays in its place with a
    /// count of 0. When a stack is used up, its item goes on with the next.
    fn recount(&mut self, bag: &[Item]) {
        for entry in &mut self.entries {
            let Entry::Items(_, items) = entry else {
                continue;
            };
            for item in items {
                let now = bag.iter().find(|b| {
                    b.id == item.id || (item.record.is_some() && b.record == item.record)
                });
                item.count = now.map_or(0, |b| b.count);
                item.id = now.map_or(item.id, |b| b.id);
            }
        }
    }

    /// What the player let go on.
    fn press(&self, (entry, item): (usize, Option<usize>)) -> Option<Press> {
        match self.entries.get(entry)? {
            Entry::Ability(id) => Some(Press::Ability(*id)),
            Entry::Items(_, items) => items.get(item.unwrap_or(0)).map(|i| Press::Item(i.id)),
        }
    }
}

/// Uses the choice as a quickbar press would, in every combat style. An item
/// outside the tactical style is given back, because the bag has to use it.
fn use_press(g: &mut crate::Game, press: Press) -> Option<u32> {
    match press {
        Press::Item(id) if g.style != CombatStyle::Tactical => return Some(id),
        Press::Ability(id) => {
            g.action_weapon_drawn = true;
            // The automatic quick cast fires when its quickbar key comes up.
            // The wheel's key is already up, so a click places the ability.
            if g.world
                .ability(id)
                .is_some_and(combat_input::is_ground_ability)
            {
                g.action_ground_held = None;
            }
        }
        Press::Item(_) | Press::Rotation => {}
    }
    combat_input::press(g, press);
    None
}

/// The enemy an attack would pick by itself, when the player has no living
/// enemy targeted and the option for it is on. In the action camera the
/// player's own aim picks the target.
fn enemy_picked(g: &crate::Game) -> Option<EntityId> {
    let on = g.menu.gameplay.auto_target_closest
        && !combat_input::action_camera(g)
        && viewer::tune::Movement::current().auto_target_closest > 0.5;
    let me = g.world.unit(PLAYER).filter(|_| on)?;
    let target = me.target.and_then(|t| g.world.unit(t));
    if target.is_some_and(|t| t.alive() && t.hostile) {
        return None;
    }
    play::targeting::nearest_hostile(
        me.position.map(|v| v as f32),
        g.rig.forward(),
        &combat_input::candidates(&g.world),
        4_000.0,
    )
}

/// The words for a refusal, as the interface's own messages have them.
fn words(g: &crate::Game, why: Refusal) -> &'static str {
    let loadouts = &input::options::LOADOUTS;
    let class = loadouts[g.menu.gameplay.loadout.min(loadouts.len() - 1)].0;
    let kit = crate::armory::kit_of(class, g.menu.gameplay.discipline_key());
    crate::hud_bridge::refusal_message(why, kit.resource)
}

fn seconds(until: u64, now: u64) -> Option<u64> {
    (until > now).then(|| (until - now).div_ceil(1_000))
}

/// Whether an ability can be used now. `None` while the global cooldown or a
/// cast hides the answer.
fn ability_state(g: &crate::Game, id: AbilityId, picked: Option<EntityId>) -> Option<State> {
    let w = &g.world;
    let left = w
        .cooldown_of(PLAYER, id)
        .and_then(|(ready, _)| seconds(ready, w.now));
    if left.is_some() {
        return Some(State {
            cooldown: left,
            why: None,
        });
    }
    let refused = |why| {
        Some(State {
            cooldown: None,
            why: Some(words(g, why)),
        })
    };
    let Some(def) = w.ability(id) else {
        return refused(Refusal::UnknownAbility);
    };
    let checked = if combat_input::is_ground_ability(def) {
        // The player has yet to choose the place.
        w.check_ready(PLAYER, id)
    } else {
        let attacks = def.range > 0 && def.heal.is_none();
        let aim = match picked.filter(|_| attacks) {
            Some(enemy) => Aim::Target(enemy),
            None => {
                let target = w.unit(PLAYER).and_then(|u| u.target);
                let aim = combat_input::aim_for(g, id);
                sim::tactical::order(w, PLAYER, Press::Ability(id), aim, target).aim
            }
        };
        w.check_aim(PLAYER, id, aim).map(|_| ())
    };
    match checked {
        Ok(()) => Some(State::default()),
        // The player turns to the target as the ability is used.
        Err(Refusal::OutOfArc) if g.menu.gameplay.auto_face_target => Some(State::default()),
        Err(Refusal::Gcd | Refusal::Busy) => None,
        Err(why) => refused(why),
    }
}

/// Whether `count` items of a kind can be used now, by the rules of
/// `World::use_medpac`, `use_stim` and `use_adrenal`.
fn item_state(g: &crate::Game, kind: ConsumableKind, count: u32) -> State {
    let refused = |why| State {
        cooldown: None,
        why: Some(why),
    };
    if count == 0 {
        return refused("None left");
    }
    let Some(me) = g.world.unit(PLAYER).filter(|u| u.alive()) else {
        return refused(words(g, Refusal::Dead));
    };
    let (until, used) = match kind {
        ConsumableKind::Medpac => (me.medpac_cooldown_until, me.medpac_used_in_combat),
        ConsumableKind::Adrenal => (me.adrenal_cooldown_until, me.adrenal_used_in_combat),
        ConsumableKind::Stim => (0, false),
    };
    if me.in_combat && used {
        return refused(words(g, Refusal::CombatLockout));
    }
    State {
        cooldown: seconds(until, g.world.now),
        why: None,
    }
}

fn total(items: &[Item]) -> u32 {
    items.iter().map(|i| i.count).sum()
}

fn state_of(g: &crate::Game, entry: &Entry, picked: Option<EntityId>) -> Option<State> {
    match entry {
        Entry::Ability(id) => ability_state(g, *id, picked),
        Entry::Items(kind, items) => Some(item_state(g, *kind, total(items))),
    }
}

/// Whether something has taken over the screen, so that the wheel has to go.
fn covered(g: &crate::Game, overlay: Option<&Overlay>, loading: bool) -> bool {
    overlay.is_some_and(Overlay::modal_open)
        || loading
        || crate::charselect::active()
        || crate::ccs::active()
        || g.menu.open
        || g.flash_prefs_open
        || g.creating
        || g.defeat.is_some()
        || g.talk.is_some()
}

/// How many pixels the wheel's unit of length is. It is the screen's height
/// times the interface's scale, or less where the wheel would not fit.
fn unit_of(screen: Vec2, hud_scale: f32, radius: f32) -> f32 {
    let room = (screen.min_element() * 0.5 - MARGIN) / (radius + REACH);
    (screen.y * hud_scale).min(room).max(1.0)
}

/// Uses what the player let go on, and draws the wheel while it is open. It
/// has to run after the input that opens and closes the wheel.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(super) fn update(
    mut commands: Commands,
    mut game: ResMut<crate::Game>,
    mut overlay: Option<ResMut<Overlay>>,
    inventory: Option<Res<PlayerInventory>>,
    (windows, ui_scale): (Query<&Window, With<PrimaryWindow>>, Res<UiScale>),
    (install, symbols, menus): (
        Option<Res<viewer::SharedInstall>>,
        Option<Res<symbols::PadSymbols>>,
        Option<Res<MenuFocusSettings>>,
    ),
    mut images: ResMut<Assets<Image>>,
    fonts: (Res<GameUiFont>, Res<super::render::GameUiFontBold>),
    loading: Query<(), With<crate::LoadingScreen>>,
    mut dots: Dots,
    mut drawn: Local<Drawn>,
) {
    let g = &mut *game;
    g.wheel_places.now = if g.menu.gameplay.ability_wheel {
        places(g).1
    } else {
        vec![]
    };
    let asked = std::mem::take(&mut g.wheel_places.asked);
    let wheel = &g.ability_wheel;
    if !wheel.open && wheel.chosen.is_none() && drawn.list.is_none() && asked.is_empty() {
        return;
    }
    let drawn = &mut *drawn;
    let covered = covered(g, overlay.as_deref(), !loading.is_empty());
    if covered {
        g.ability_wheel.cancel();
    }
    let mut presses = vec![];
    if let Some(choice) = g.ability_wheel.chosen.take() {
        // The list goes too. If the wheel is already open again, it gets a
        // new one.
        presses.extend(drawn.list.take().and_then(|list| list.press(choice)));
    }
    // A quick key whose place on the wheel holds items uses the best one.
    for kind in asked.into_iter().filter(|_| !covered) {
        match items_of(g, inventory.as_deref(), kind).first() {
            Some(best) => presses.push(Press::Item(best.id)),
            None => {
                let text = format!("{}: none left in your bag.", kind_name(kind));
                g.log.push(text);
            }
        }
    }
    for press in presses {
        if let Some(item) = use_press(g, press) {
            if let Some(o) = overlay.as_deref_mut() {
                let args = vec![flash_hud::Value::Number(f64::from(item))];
                let command = super::commands::USE_LINED_UP_ITEM;
                o.local_commands.push((command.into(), args));
            } else {
                g.log
                    .push("Items cannot be used while SWTOR's interface is off.".into());
            }
        }
    }
    if !g.ability_wheel.open {
        if g.wheel_places.edit_asked {
            // The edit mode draws the wheel from the next frame on.
            return;
        }
        drawn.picture.hide(&mut commands);
        drawn.list = None;
        // The next opening starts empty and is filled in its first frame, so
        // it can never choose from an old list.
        g.ability_wheel.set_entries(vec![], vec![]);
        return;
    }

    let list = match &mut drawn.list {
        Some(list) => {
            if let Some(inventory) = inventory.as_ref().filter(|i| i.is_changed()) {
                list.recount(&usable_items(inventory));
            }
            list
        }
        none => {
            let list = none.insert(List::new(g, inventory.as_deref()));
            drawn.states = vec![State::default(); list.entries.len()];
            list
        }
    };
    g.ability_wheel
        .set_entries(list.groups.clone(), list.rims());
    let Ok(window) = windows.single() else {
        return;
    };
    let screen = Vec2::new(window.width(), window.height()) / ui_scale.0.max(0.01);
    let ring = g.ability_wheel.ring();
    let pointer = g.ability_wheel.pointer;

    let picked = enemy_picked(g);
    let mut icon = |name: &str| drawn.icons.get(name, install.as_deref(), &mut images);
    let mut entries = Vec::with_capacity(ring.entries.len());
    for place in &ring.entries {
        let entry = &list.entries[place.index];
        let state = &mut drawn.states[place.index];
        if let Some(now) = state_of(g, entry, picked) {
            *state = now;
        }
        entries.push(match entry {
            Entry::Ability(id) => {
                let text = crate::armory::effect_text(*id);
                Face {
                    name: text.name.to_string(),
                    icon: icon(&text.icon),
                    count: None,
                    on: is_toggle_on(g, *id),
                    state: *state,
                    behind: 0,
                    note: None,
                    tag: None,
                    carried: false,
                    words: 1.0,
                }
            }
            Entry::Items(_, items) => {
                // The best one that is left stands for the kind.
                let best = items.iter().find(|i| i.count > 0).unwrap_or(&items[0]);
                let open = place.lit && !ring.rim.is_empty();
                Face {
                    name: best.name.clone(),
                    icon: icon(&best.icon),
                    count: Some(total(items)),
                    on: false,
                    state: *state,
                    behind: if open {
                        0
                    } else {
                        (items.len() - 1).min(STACKED)
                    },
                    note: None,
                    tag: None,
                    carried: false,
                    words: 1.0,
                }
            }
        });
    }
    let lit = g.ability_wheel.lit.and_then(|lit| list.entries.get(lit));
    let rim = match lit {
        Some(Entry::Items(kind, items)) => ring
            .rim
            .iter()
            .map(|place| {
                let item = &items[place.index];
                Face {
                    name: item.name.clone(),
                    icon: icon(&item.icon),
                    count: Some(item.count),
                    on: false,
                    state: item_state(g, *kind, item.count),
                    behind: 0,
                    note: None,
                    tag: None,
                    carried: false,
                    words: 1.0,
                }
            })
            .collect(),
        _ => vec![],
    };

    // A quick key uses the best item of a kind, and no other one in the rim.
    let other_item = ring.rim.iter().any(|place| place.lit && place.index > 0);
    let family = symbols.map_or_else(Family::default, |symbols| symbols.family);
    let quick = lit
        .filter(|_| !other_item)
        .and_then(|entry| wheel_edit::quick_key(g, entry.slot(), family));
    // The edit mode needs the menu focus.
    let idle = menus
        .filter(|menus| menus.enabled)
        .map(|_| wheel_edit::way_in(g, family));

    let view = View {
        screen,
        unit: unit_of(screen, g.menu.hud_scale_value(), ring.radius),
        ring,
        entries,
        rim,
        idle,
        quick,
        question: None,
    };
    let fonts = [fonts.0.0.clone(), fonts.1.0.clone()];
    drawn
        .picture
        .show(&mut commands, fonts, view, pointer, &mut dots);
}

/// From the drawing's left top corner to the wheel's middle, in design units.
fn middle(radius: f32) -> f32 {
    (radius + REACH) * TALL
}

/// Where the pointer is. In the very middle it would cover what the middle
/// says, so it is not shown there.
fn dot_node(paint: &Paint, v: &View, [x, y]: [f32; 2]) -> Node {
    let at = |to: f32| middle(v.ring.radius) + to * TALL - DOT * 0.5;
    let says = v.idle.is_some() || v.ring.entries.iter().any(|place| place.lit);
    let covers = says && x.hypot(y) < 0.01;
    Node {
        display: if covers { Display::None } else { Display::Flex },
        border: UiRect::all(Val::Px((1.5 * paint.scale).max(1.0))),
        border_radius: BorderRadius::MAX,
        ..paint.place(at(x), at(y), DOT, DOT)
    }
}

/// How a square stands out from the others.
#[derive(Clone, Copy, PartialEq)]
enum Mark {
    Plain,
    /// The lit entry, while its rim is open.
    Open,
    /// What letting go uses.
    Chosen,
}

/// Nothing here takes the mouse. No node is a button, and nodes let the mouse
/// through unless they are told not to.
fn draw(commands: &mut Commands, paint: &Paint, v: &View, pointer: [f32; 2]) -> Entity {
    let c = middle(v.ring.radius);
    let corner = v.screen * 0.5 - Vec2::splat(c * paint.scale);
    let node = Node {
        position_type: PositionType::Absolute,
        left: Val::Px(corner.x),
        top: Val::Px(corner.y),
        width: paint.px(c * 2.0),
        height: paint.px(c * 2.0),
        ..default()
    };
    let chosen = if v.ring.rim.is_empty() {
        Mark::Chosen
    } else {
        Mark::Open
    };
    commands
        .spawn((Root, node, GlobalZIndex(LAYER), bevy::ui::FocusPolicy::Pass))
        .with_children(|b| {
            centre(b, paint, v);
            // The lit ones come last, over their neighbours.
            for lit in [false, true] {
                let mark = if lit { chosen } else { Mark::Plain };
                let shown = v.ring.entries.iter().zip(&v.entries);
                for (place, face) in shown.filter(|(place, _)| place.lit == lit) {
                    square(b, paint, c, place, face, mark);
                    if let Some(tag) = &face.tag {
                        beside(b, paint, c, place, tag);
                    }
                }
            }
            for lit in [false, true] {
                let mark = if lit { Mark::Chosen } else { Mark::Plain };
                let shown = v.ring.rim.iter().zip(&v.rim);
                for (place, face) in shown.filter(|(place, _)| place.lit == lit) {
                    square(b, paint, c, place, face, mark);
                }
            }
            b.spawn((
                Dot,
                dot_node(paint, v, pointer),
                BackgroundColor(ui_theme::TEXT_PRIMARY),
                BorderColor::all(Color::BLACK.with_alpha(0.85)),
            ));
            if let Some(question) = &v.question {
                ask(b, paint, c, question);
            }
        })
        .id()
}

/// One entry or rim item, with the frames behind it. `c` is the wheel's
/// middle.
fn square(to: &mut Parent, paint: &Paint, c: f32, place: &Place, face: &Face, mark: Mark) {
    let side = ENTRY_SIZE * TALL * place.scale;
    let out = Vec2::from(place.centre).normalize_or_zero();
    let at = Vec2::splat(c - side * 0.5) + Vec2::from(place.centre) * TALL;
    for nth in (1..=face.behind).rev() {
        let at = at + out * side * STACK_STEP * nth as f32;
        to.spawn((
            tactical_ui::slot_node(paint, at.x, at.y, side),
            BackgroundColor(ui_theme::INPUT_BG),
            BorderColor::all(ui_theme::BORDER_PANEL),
        ));
    }
    let (rim, glow) = match mark {
        Mark::Plain if face.carried => (ui_theme::BORDER_ACCENT, ui_theme::card_shadow()),
        Mark::Plain => (ui_theme::BORDER_PANEL, ui_theme::card_shadow()),
        Mark::Open => (ui_theme::BORDER_ACCENT, ui_theme::card_shadow()),
        Mark::Chosen => (ui_theme::BORDER_GOLD, ui_theme::gold_glow()),
    };
    to.spawn((
        tactical_ui::slot_node(paint, at.x, at.y, side),
        BackgroundColor(ui_theme::INPUT_BG),
        BorderColor::all(rim),
        glow,
    ))
    .with_children(|b| {
        // What the player picked up is faint in its old place.
        let light = if face.state.dim() || face.carried {
            0.38
        } else {
            1.0
        };
        // The size counts only for the name of something without an icon.
        let size = side * face.words;
        tactical_ui::slot_face(b, paint, size, &face.name, face.icon.as_ref(), light);
        if let Some(count) = face.count {
            tactical_ui::corner(b, paint, count.to_string(), 14.0);
        }
        if face.on {
            tactical_ui::corner(b, paint, "ON".into(), 14.0);
        }
        if let Some(left) = face.state.cooldown {
            b.spawn((
                Text::new(left.to_string()),
                ui_theme::text_font(tactical_ui::bold(paint), side * 0.4 * paint.scale),
                TextColor(ui_theme::TEXT_PRIMARY),
                tactical_ui::shadow(paint),
            ));
        }
    });
}

/// The height of a gamepad button on the wheel, and the room between two.
const TALL_BUTTON: f32 = 26.0;
const BETWEEN: f32 = 3.0;
/// The room for the word in front of a button that has to be held.
const HOLD_WIDE: f32 = 40.0;

/// Some text on the wheel. It wraps at `wide` design units.
fn line(to: &mut Parent, paint: &Paint, text: &str, size: f32, tone: Color, wide: f32) {
    to.spawn((
        Text::new(text),
        ui_theme::text_font(tactical_ui::bold(paint), size * paint.scale),
        TextColor(tone),
        TextLayout::justify(Justify::Center),
        tactical_ui::shadow(paint),
        Node {
            max_width: paint.px(wide),
            ..default()
        },
    ));
}

/// Draws gamepad buttons into a row.
fn draw_buttons(row: &mut Parent, paint: &Paint, family: Family, buttons: &Buttons) {
    if buttons.hold {
        line(row, paint, "Hold", 16.0, ui_theme::TEXT_PRIMARY, HOLD_WIDE);
    }
    for button in &buttons.names {
        let symbol = Symbol::Button(*button);
        let size = TALL_BUTTON * paint.scale;
        symbols::draw(row, family, symbol, size, tactical_ui::bold(paint));
    }
}

/// Draws what stands beside a place, on its outer side.
fn beside(to: &mut Parent, paint: &Paint, c: f32, place: &Place, tag: &Tag) {
    /// The room between the square and the first button.
    const AWAY: f32 = 5.0;
    let size = match tag {
        Tag::Buttons(_, buttons) => {
            let wide = |b: &PadButton| if symbols::is_wide(*b) { 1.6 } else { 1.0 };
            let wide: f32 = buttons.names.iter().map(wide).sum();
            let gaps = BETWEEN * buttons.names.len().saturating_sub(1) as f32;
            let word = if buttons.hold {
                HOLD_WIDE + BETWEEN
            } else {
                0.0
            };
            Vec2::new(TALL_BUTTON * wide + gaps + word, TALL_BUTTON)
        }
        Tag::Number(_) => Vec2::new(36.0, 24.0),
    };
    // The square and this do not touch, whatever the direction.
    let out = Vec2::from(place.centre).normalize_or_zero();
    let clear = (Vec2::splat(ENTRY_SIZE * TALL * LIT_SCALE) + size) * 0.5 + AWAY;
    let far = (clear / out.abs().max(Vec2::splat(0.001))).min_element();
    let at = Vec2::splat(c) + Vec2::from(place.centre) * TALL + out * far - size * 0.5;
    to.spawn(Node {
        align_items: AlignItems::Center,
        justify_content: JustifyContent::Center,
        column_gap: paint.px(BETWEEN),
        ..paint.place(at.x, at.y, size.x, size.y)
    })
    .with_children(|b| match tag {
        Tag::Buttons(family, buttons) => draw_buttons(b, paint, *family, buttons),
        Tag::Number(number) => {
            b.spawn((
                Text::new(format!("Q{number}")),
                ui_theme::text_font(tactical_ui::bold(paint), 19.0 * paint.scale),
                TextColor(ui_theme::TEXT_PRIMARY),
                TextLayout::no_wrap(),
                tactical_ui::shadow(paint),
            ));
        }
    });
}

/// What the middle of the wheel says now.
fn said(v: &View) -> Option<Middle> {
    if v.entries.is_empty() {
        return Some(Middle {
            name: Some("Nothing to use".into()),
            ..default()
        });
    }
    let lit = |places: &[Place], faces: &[Face]| {
        let at = places.iter().position(|p| p.lit)?;
        faces.get(at).cloned()
    };
    let Some(face) = lit(&v.ring.rim, &v.rim).or_else(|| lit(&v.ring.entries, &v.entries)) else {
        return v.idle.clone();
    };
    let note = match (face.state.why, face.state.cooldown) {
        (Some(why), _) => Some(why.to_string()),
        (None, Some(1)) => Some("Ready in 1 second".into()),
        (None, Some(left)) => Some(format!("Ready in {left} seconds")),
        (None, None) if face.on => Some("Switched on".into()),
        (None, None) => face.note.map(|note| note.to_string()),
    };
    Some(Middle {
        name: Some(match face.count {
            Some(count) if count > 0 => format!("{} x{count}", face.name),
            _ => face.name,
        }),
        quick: v.quick.clone(),
        note,
        warns: face.state.why.is_some(),
    })
}

/// The middle of the wheel: what it says on a dark disc, and arrows over and
/// under it when the ring turns.
fn centre(to: &mut Parent, paint: &Paint, v: &View) {
    let c = middle(v.ring.radius);
    let said = said(v);
    if said.is_none() && !v.ring.turns {
        return;
    }
    // It ends just inside the lit entry.
    let r = ((v.ring.radius - ENTRY_SIZE * LIT_SCALE * 0.5) * TALL - 4.0).min(DISC);
    to.spawn((
        Node {
            border: UiRect::all(Val::Px(1.0)),
            border_radius: BorderRadius::MAX,
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            row_gap: paint.px(4.0),
            ..paint.place(c - r, c - r, r * 2.0, r * 2.0)
        },
        BackgroundColor(tactical_ui::BAND.with_alpha(0.78)),
        BorderColor::all(ui_theme::BORDER_SUBTLE),
    ))
    .with_children(|b| {
        let Some(said) = said else { return };
        let wide = r * 1.7;
        if let Some(name) = &said.name {
            line(b, paint, name, 19.0, ui_theme::TEXT_HEADER_GOLD, wide);
        }
        // The button or the text, and never both.
        match &said.quick {
            Some(Tag::Buttons(family, buttons)) => {
                let row = Node {
                    align_items: AlignItems::Center,
                    column_gap: paint.px(BETWEEN),
                    ..default()
                };
                b.spawn(row)
                    .with_children(|b| draw_buttons(b, paint, *family, buttons));
            }
            Some(Tag::Number(number)) => {
                let text = format!("Quick Key {number}");
                line(b, paint, &text, 16.0, ui_theme::TEXT_PRIMARY, wide);
            }
            None => {}
        }
        if let Some(note) = &said.note {
            let tone = if said.warns {
                ui_theme::TEXT_DANGER
            } else {
                ui_theme::TEXT_COUNT
            };
            line(b, paint, note, 15.0, tone, wide);
        }
    });
    if v.ring.turns {
        // While a rim is open, the mouse wheel steps through its items
        // instead, so the arrows are faint.
        let tone = if v.ring.rim.is_empty() {
            ui_theme::BORDER_ACCENT.with_alpha(1.0)
        } else {
            ui_theme::BORDER_SUBTLE
        };
        for (y, point) in [(-0.8, Point::Up), (0.8, Point::Down)] {
            tactical_ui::chevron(to, paint, (c, c + r * y), 14.0, point, tone);
        }
    }
}

/// Draws a question over the middle of the wheel. Each answer has a line of its
/// own.
fn ask(to: &mut Parent, paint: &Paint, c: f32, question: &Question) {
    /// How wide the panel is, and how wide the text in it can get.
    const WIDE: f32 = 460.0;
    const TEXT: f32 = WIDE - 2.0 * 22.0;
    let column = |gap: f32| Node {
        flex_direction: FlexDirection::Column,
        align_items: AlignItems::Center,
        justify_content: JustifyContent::Center,
        row_gap: paint.px(gap),
        ..default()
    };
    // The panel is as high as its text, so a node of the wheel's size keeps it
    // in the middle.
    let whole = Node {
        position_type: PositionType::Absolute,
        width: paint.px(c * 2.0),
        height: paint.px(c * 2.0),
        ..column(0.0)
    };
    let panel = Node {
        width: paint.px(WIDE),
        padding: UiRect::axes(paint.px(22.0), paint.px(18.0)),
        border: UiRect::all(Val::Px(1.0)),
        border_radius: ui_theme::radius(ui_theme::RADIUS_SM),
        ..column(10.0)
    };
    to.spawn(whole).with_children(|b| {
        b.spawn((
            panel,
            BackgroundColor(ui_theme::PANEL_BG.with_alpha(1.0)),
            BorderColor::all(ui_theme::BORDER_GOLD),
        ))
        .with_children(|b| {
            line(
                b,
                paint,
                &question.title,
                22.0,
                ui_theme::TEXT_HEADER_GOLD,
                TEXT,
            );
            line(b, paint, &question.text, 18.0, ui_theme::TEXT_PRIMARY, TEXT);
            let answers = Node {
                width: paint.px(TEXT),
                align_items: AlignItems::Start,
                margin: UiRect::top(paint.px(4.0)),
                ..column(9.0)
            };
            b.spawn(answers).with_children(|b| {
                for (symbol, text) in &question.answers {
                    let row = Node {
                        align_items: AlignItems::Center,
                        column_gap: paint.px(10.0),
                        ..default()
                    };
                    b.spawn(row).with_children(|b| {
                        let (tone, wide) = match symbol {
                            Some(symbol) => {
                                let (size, bold) = (30.0 * paint.scale, tactical_ui::bold(paint));
                                symbols::draw(b, question.family, *symbol, size, bold);
                                (ui_theme::TEXT_PRIMARY, TEXT - 40.0)
                            }
                            None => (ui_theme::TEXT_MUTED, TEXT),
                        };
                        b.spawn((
                            Text::new(text),
                            ui_theme::text_font(tactical_ui::bold(paint), 18.0 * paint.scale),
                            TextColor(tone),
                            tactical_ui::shadow(paint),
                            Node {
                                max_width: paint.px(wide),
                                ..default()
                            },
                        ));
                    });
                }
            });
        });
    });
}

/// The abilities the wheel holds, and how many of them are from the bar.
#[cfg(test)]
pub(super) fn held(g: &crate::Game) -> (Vec<AbilityId>, usize) {
    let list = List::new(g, None);
    let ids = list.entries.iter().filter_map(|e| match e {
        Entry::Ability(id) => Some(*id),
        Entry::Items(..) => None,
    });
    (ids.collect(), list.groups[0])
}

#[cfg(test)]
mod tests {
    use super::*;
    use play::Intent;
    use play::camera::Mode;
    use play::wheel::Wheel;

    const HIT: AbilityId = AbilityId(77);
    const PUSH: AbilityId = AbilityId(78);
    const PASSIVE: AbilityId = AbilityId(79);
    const SHIELD: AbilityId = AbilityId(80);
    const BLAST: AbilityId = AbilityId(81);
    const FOE: EntityId = EntityId(900);

    fn game() -> crate::Game {
        let mut g = openhero_state::new_game(false);
        g.style = CombatStyle::Classic;
        g.rig.mode = Mode::Classic;
        g.world.set_rules(sim::Rules::default());
        g.menu.gameplay.auto_target_closest = false;
        g.menu.gameplay.auto_face_target = true;
        let mut passive = sim::AbilityDef::instant(PASSIVE, 0, 0);
        passive.on_gcd = false;
        let mut blast = sim::AbilityDef::instant(BLAST, 100, 3_000);
        blast.target_rule = sim::TargetRule::GroundAoE;
        g.world.abilities.extend([
            sim::AbilityDef::instant(HIT, 100, 1_000),
            sim::AbilityDef::instant(PUSH, 100, 1_000),
            passive,
            sim::AbilityDef::instant(SHIELD, 0, 0),
            blast,
        ]);
        g.basic = HIT;
        g.bar = vec![PUSH, HIT, PASSIVE, PUSH];
        g.known = vec![HIT, PASSIVE, SHIELD, PUSH];
        g.world.units.retain(|u| u.id == PLAYER);
        g.world
            .units
            .push(sim::Unit::new(FOE, 1_000, [200, 0, 0], true));
        let me = &mut g.world.units[0];
        me.position = [0, 0, 0];
        me.level = 1;
        me.target = Some(FOE);
        g.queued.clear();
        g
    }

    /// A bag with these items: the id, the record, the name, the rating and
    /// how many.
    fn bag(items: &[(u32, &str, &str, u32, u32)]) -> PlayerInventory {
        let mut inv = PlayerInventory::default();
        inv.bag.iter_mut().for_each(|slot| *slot = None);
        for (n, (id, record, name, rating, count)) in items.iter().enumerate() {
            inv.bag[n] = Some(flash_hud::panels::ItemEntry {
                id: *id,
                name: (*name).into(),
                is_consumable: true,
                item_rating: *rating,
                stack_count: *count,
                ..default()
            });
            inv.item_records.insert(*id, (*record).into());
        }
        inv
    }

    fn supplies() -> PlayerInventory {
        bag(&[
            (1, "itm.potion.adrenal", "Attack Adrenal", 40, 1),
            (2, "itm.potion.medpac.small", "Small Medpac", 40, 2),
            (3, "itm.potion.medpac.large", "Large Medpac", 320, 1),
            (4, "itm.potion.medpac.small", "Small Medpac", 40, 5),
            // A companion's gift is not for the wheel.
            (5, "itm.gift.toy", "Toy", 40, 1),
        ])
    }

    fn abilities(list: &List) -> Vec<AbilityId> {
        let id = |e: &Entry| match e {
            Entry::Ability(id) => Some(*id),
            Entry::Items(..) => None,
        };
        list.entries.iter().filter_map(id).collect()
    }

    fn kinds(list: &List) -> Vec<(ConsumableKind, Vec<(u32, u32)>)> {
        let kind = |e: &Entry| match e {
            Entry::Ability(_) => None,
            Entry::Items(kind, items) => {
                Some((*kind, items.iter().map(|i| (i.id, i.count)).collect()))
            }
        };
        list.entries.iter().filter_map(kind).collect()
    }

    #[test]
    fn the_list_is_the_bar_then_items_then_other_abilities() {
        let list = List::new(&game(), Some(&supplies()));
        assert_eq!(abilities(&list), [PUSH, HIT, SHIELD]);
        assert_eq!(
            kinds(&list),
            [
                (ConsumableKind::Medpac, vec![(3, 1), (2, 7)]),
                (ConsumableKind::Adrenal, vec![(1, 1)]),
            ]
        );
        assert_eq!(list.groups, [2, 2, 0, 1]);
        assert_eq!(list.rims(), [0, 0, 2, 1, 0]);
        // With no bag there are only abilities.
        assert_eq!(List::new(&game(), None).groups, [2, 0, 0, 1]);
    }

    #[test]
    fn toggles_have_a_group_and_keep_their_place_on_the_bar() {
        const STANCE: AbilityId = AbilityId(90);
        let mut g = game();
        // It costs nothing and does nothing at once, as a passive does.
        let mut stance = sim::AbilityDef::instant(STANCE, 0, 0);
        stance.on_gcd = false;
        assert!(is_passive(&stance));
        stance.flags.modal_group = Some(1);
        g.world.abilities.push(stance);
        g.known.insert(0, STANCE);
        let list = List::new(&g, Some(&supplies()));
        assert_eq!(list.groups, [2, 2, 1, 1]);
        assert_eq!(list.entries[4], Entry::Ability(STANCE));
        assert_eq!(abilities(&list), [PUSH, HIT, STANCE, SHIELD]);
        assert!(!is_toggle_on(&g, STANCE));

        g.bar = vec![PUSH, PASSIVE, STANCE, HIT];
        let list = List::new(&g, None);
        assert_eq!(abilities(&list), [PUSH, STANCE, HIT, SHIELD]);
        assert_eq!(list.groups, [3, 0, 0, 1]);
    }

    #[test]
    fn the_dual_bars_come_first_while_they_are_used() {
        let mut g = game();
        g.menu.gameplay.action_bar_style = ActionBarStyle::EsoDual5Plus1;
        g.action_bars.slots = default();
        g.action_bars.slots[0] = BarSlot::Ability(HIT);
        g.action_bars.slots[7] = BarSlot::Ability(PUSH);
        assert_eq!(abilities(&List::new(&g, None))[..2], [PUSH, HIT]);
        g.style = CombatStyle::Action;
        g.rig.mode = Mode::Action;
        assert_eq!(abilities(&List::new(&g, None)), [HIT, PUSH, SHIELD]);
    }

    #[test]
    fn an_item_that_runs_out_keeps_its_place() {
        let mut list = List::new(&game(), Some(&supplies()));
        // The large one is gone, and so is one stack of the small one.
        let left = bag(&[(4, "itm.potion.medpac.small", "Small Medpac", 40, 5)]);
        list.recount(&usable_items(&left));
        assert_eq!(list.rims(), [0, 0, 2, 1, 0]);
        assert_eq!(kinds(&list)[0].1, [(3, 0), (4, 5)]);
        assert_eq!(list.press((2, Some(1))), Some(Press::Item(4)));
        let g = game();
        let Entry::Items(kind, items) = &list.entries[2] else {
            panic!("medpacs");
        };
        assert_eq!(item_state(&g, *kind, items[0].count).why, Some("None left"));
        assert!(!item_state(&g, *kind, items[1].count).dim());
        assert!(!state_of(&g, &list.entries[2], None).unwrap().dim());
        assert!(state_of(&g, &list.entries[3], None).unwrap().dim());
    }

    #[test]
    fn the_players_own_order_loses_nothing() {
        use ConsumableKind::{Adrenal, Medpac, Stim};
        use WheelSlot::{Ability, Items};
        let mut g = game();
        let own = [
            Ability(PUSH),
            Ability(HIT),
            Items(Medpac),
            Items(Stim),
            Items(Adrenal),
            Ability(SHIELD),
        ];
        assert_eq!(places(&g).1, own);
        // The character no longer has the third ability, so the first one that
        // has no place yet stands there.
        let gone = Ability(AbilityId(1));
        g.wheel_places.layout = vec![Items(Adrenal), Ability(SHIELD), gone, Ability(HIT)];
        let now = [
            Items(Adrenal),
            Ability(SHIELD),
            Ability(PUSH),
            Ability(HIT),
            Items(Medpac),
            Items(Stim),
        ];
        assert_eq!(places(&g), (vec![6], now.to_vec()));
        // The bag has no stim. The open wheel leaves it out, and the places of
        // the quick keys stay as they are.
        let list = List::new(&g, Some(&supplies()));
        assert_eq!((&list.groups[..], list.entries.len()), (&[5][..], 5));
        assert_eq!(abilities(&list), [SHIELD, PUSH, HIT]);
    }

    #[test]
    fn a_quick_key_asks_for_the_best_item_of_its_kind() {
        let g = game();
        let best = |kind| items_of(&g, Some(&supplies()), kind).first().map(|i| i.id);
        assert_eq!(best(ConsumableKind::Medpac), Some(3));
        assert_eq!(best(ConsumableKind::Stim), None);

        let _alone = alone();
        let mut app = app();
        with_game(&mut app, |g| {
            g.menu.gameplay.ability_wheel = true;
            g.wheel_places.asked = vec![ConsumableKind::Stim];
        });
        app.update();
        with_game(&mut app, |g| {
            assert!(g.wheel_places.asked.is_empty());
            let said = g.log.last().cloned().unwrap_or_default();
            assert!(said.ends_with("none left in your bag."), "{said}");
            assert_eq!(g.wheel_places.now, places(g).1);
            g.menu.gameplay.ability_wheel = false;
        });
        app.update();
        with_game(&mut app, |g| assert!(g.wheel_places.now.is_empty()));
    }

    #[test]
    fn a_choice_is_read_from_the_list() {
        let list = List::new(&game(), Some(&supplies()));
        assert_eq!(list.press((0, None)), Some(Press::Ability(PUSH)));
        assert_eq!(list.press((2, Some(1))), Some(Press::Item(2)));
        assert_eq!(list.press((3, Some(0))), Some(Press::Item(1)));
        assert_eq!(list.press((2, Some(9))), None);
        assert_eq!(list.press((9, None)), None);
    }

    #[test]
    fn each_style_uses_the_choice_its_own_way() {
        let mut g = game();
        assert_eq!(use_press(&mut g, Press::Item(4)), Some(4));
        assert_eq!(use_press(&mut g, Press::Ability(HIT)), None);
        assert_eq!(uses(&g), [HIT]);

        let mut g = game();
        g.style = CombatStyle::Tactical;
        assert_eq!(use_press(&mut g, Press::Item(4)), None);
        assert_eq!(use_press(&mut g, Press::Ability(HIT)), None);
        let lined: Vec<_> = g.tactical.orders.iter().map(|o| o.press).collect();
        assert_eq!(lined, [Press::Item(4), Press::Ability(HIT)]);
    }

    #[test]
    fn what_cannot_be_used_is_dim_and_says_why() {
        let mut g = game();
        assert_eq!(ability_state(&g, HIT, None), Some(State::default()));
        // Too far away.
        g.world.units[1].position = [5_000, 0, 0];
        let state = ability_state(&g, HIT, None).unwrap();
        assert_eq!((state.dim(), state.why), (true, Some("Out of range")));
        // A place on the ground is chosen later.
        assert_eq!(ability_state(&g, BLAST, None), Some(State::default()));
        // The global cooldown hides the answer.
        g.world.units[0].gcd_until = g.world.now + 1_000;
        assert_eq!(ability_state(&g, HIT, None), None);

        let slot = g.world.abilities.iter().position(|d| d.id == HIT).unwrap();
        let ready = g.world.now + 4_500;
        g.world.units[0].caster.cooldowns.push((slot as u32, ready));
        assert_eq!(ability_state(&g, HIT, None).unwrap().cooldown, Some(5));
    }

    #[test]
    fn items_follow_their_own_cooldowns() {
        let mut g = game();
        let now = g.world.now;
        g.world.units[0].medpac_cooldown_until = now + 3_000;
        assert_eq!(item_state(&g, ConsumableKind::Medpac, 1).cooldown, Some(3));
        assert!(!item_state(&g, ConsumableKind::Adrenal, 1).dim());
        let me = &mut g.world.units[0];
        (me.in_combat, me.adrenal_used_in_combat) = (true, true);
        assert!(item_state(&g, ConsumableKind::Adrenal, 1).why.is_some());
        assert!(!item_state(&g, ConsumableKind::Stim, 1).dim());
    }

    #[test]
    fn everything_stays_on_the_screen() {
        for (w, h) in [
            (640.0, 480.0),
            (1280.0, 800.0),
            (600.0, 1080.0),
            (3840.0, 2160.0),
        ] {
            for hud in [0.5, 1.0, 1.5] {
                let screen = Vec2::new(w, h);
                for step in 0..36 {
                    let mut wheel = Wheel::default();
                    wheel.set_entries(vec![12, 10, 6], vec![9; 28]);
                    wheel.open();
                    let (s, c) = (step as f32 * 10.0).to_radians().sin_cos();
                    wheel.point(s * 0.2, c * 0.2);
                    wheel.point(s, c);
                    let ring = wheel.ring();
                    let unit = unit_of(screen, hud, ring.radius);
                    let room = screen.min_element() * 0.5;
                    let dot = Vec2::from(wheel.pointer).length() * unit;
                    assert!(dot + DOT * 0.5 * unit / TALL <= room, "{w}x{h} {hud}");
                    for p in ring.entries.iter().chain(&ring.rim) {
                        let half = ENTRY_SIZE * p.scale * 0.5;
                        let far = Vec2::from(p.centre).abs().max_element() + half;
                        assert!(far * unit <= room, "{w}x{h} {hud}");
                    }
                }
            }
        }
        // It follows the interface's scale while there is room.
        let screen = Vec2::new(1920.0, 1080.0);
        assert!(unit_of(screen, 0.5, 0.15) < unit_of(screen, 1.0, 0.15));
    }

    fn uses(g: &crate::Game) -> Vec<AbilityId> {
        let used = |i: &Intent| match i {
            Intent::Use { ability, .. } => Some(*ability),
            _ => None,
        };
        g.queued.iter().filter_map(used).collect()
    }

    /// The character creator's tests switch its screen on for the whole
    /// program, and the wheel does not open over it. They hold this lock.
    fn alone() -> std::sync::MutexGuard<'static, ()> {
        crate::flash::LIVE_STATE_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    fn app() -> App {
        let mut app = App::new();
        app.insert_resource(game())
            .insert_resource(supplies())
            .init_resource::<UiScale>()
            .init_resource::<GameUiFont>()
            .init_resource::<crate::flash::render::GameUiFontBold>()
            .init_resource::<Assets<Image>>()
            .add_systems(Update, update);
        app.world_mut().spawn((Window::default(), PrimaryWindow));
        app
    }

    fn with_game<T>(app: &mut App, f: impl FnOnce(&mut crate::Game) -> T) -> T {
        f(&mut app.world_mut().resource_mut::<crate::Game>())
    }

    fn root(app: &mut App) -> Option<Entity> {
        let mut q = app.world_mut().query_filtered::<Entity, With<Root>>();
        let all: Vec<_> = q.iter(app.world()).collect();
        assert!(all.len() <= 1);
        all.first().copied()
    }

    #[test]
    fn letting_go_uses_the_entry_that_was_shown_and_only_once() {
        let _alone = alone();
        let mut app = app();
        app.update();
        assert_eq!(root(&mut app), None, "nothing is drawn while closed");
        with_game(&mut app, |g| g.ability_wheel.open());
        app.update();
        assert!(root(&mut app).is_some());
        with_game(&mut app, |g| {
            assert_eq!(g.ability_wheel.groups, [2, 2, 0, 1]);
            g.ability_wheel.point(0.0, -0.12);
            assert_eq!(g.ability_wheel.lit, Some(0));
            // The bar changes while the wheel is open.
            g.bar = vec![HIT, PUSH];
        });
        app.update();
        with_game(&mut app, |g| g.ability_wheel.release());
        app.update();
        app.update();
        assert_eq!(root(&mut app), None);
        with_game(&mut app, |g| {
            assert_eq!(uses(g), [PUSH]);
            assert_eq!(g.ability_wheel.chosen, None);
        });
    }

    #[test]
    fn a_ground_ability_waits_for_its_place_after_the_wheel_closes() {
        let _alone = alone();
        let mut app = app();
        with_game(&mut app, |g| {
            g.bar = vec![BLAST];
            g.ability_wheel.open();
        });
        app.update();
        with_game(&mut app, |g| {
            g.ability_wheel.point(0.0, -0.12);
            g.ability_wheel.release();
        });
        app.update();
        app.update();
        with_game(&mut app, |g| {
            assert_eq!(g.ground_aim, Some(BLAST));
            assert!(g.ground_point.is_some() && uses(g).is_empty());
        });
    }

    #[test]
    fn a_menu_closes_it_with_no_use() {
        let _alone = alone();
        let mut app = app();
        with_game(&mut app, |g| g.ability_wheel.open());
        app.update();
        with_game(&mut app, |g| {
            g.ability_wheel.point(0.0, -0.12);
            g.ability_wheel.release();
            g.menu.open = true;
        });
        app.update();
        assert_eq!(root(&mut app), None);
        with_game(&mut app, |g| assert!(uses(g).is_empty()));
    }

    #[test]
    fn the_pointer_moves_without_drawing_again() {
        let _alone = alone();
        let mut app = app();
        with_game(&mut app, |g| g.ability_wheel.open());
        app.update();
        let before = root(&mut app);
        let mut dots = app.world_mut().query_filtered::<&Node, With<Dot>>();
        let was = dots.single(app.world()).unwrap().left;
        with_game(&mut app, |g| g.ability_wheel.point(0.02, 0.0));
        app.update();
        assert_eq!(root(&mut app), before);
        assert_ne!(dots.single(app.world()).unwrap().left, was);
        // Lighting an entry draws it again.
        with_game(&mut app, |g| g.ability_wheel.point(0.1, 0.0));
        app.update();
        assert!(root(&mut app).is_some_and(|now| Some(now) != before));
        // Nothing in it answers the mouse.
        let mut answering = app.world_mut().query_filtered::<(), With<Interaction>>();
        assert_eq!(answering.iter(app.world()).count(), 0);
    }

    #[test]
    fn a_kind_with_several_items_stands_on_a_stack_and_opens_a_rim() {
        let _alone = alone();
        let mut app = app();
        with_game(&mut app, |g| g.ability_wheel.open());
        app.update();
        let at = with_game(&mut app, |g| {
            let ring = g.ability_wheel.ring();
            ring.entries.iter().find(|p| p.index == 2).unwrap().centre
        });
        with_game(&mut app, |g| g.ability_wheel.point(at[0], at[1]));
        app.update();
        let texts = |app: &mut App| {
            let mut q = app.world_mut().query::<&Text>();
            q.iter(app.world()).map(|t| t.0.clone()).collect::<Vec<_>>()
        };
        assert!(texts(&mut app).contains(&"Large Medpac x1".to_string()));
        with_game(&mut app, |g| g.ability_wheel.scroll(1));
        app.update();
        assert!(texts(&mut app).contains(&"Small Medpac x7".to_string()));
    }
}
