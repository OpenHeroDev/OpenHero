//! What the shared menu focus ([`crate::menu_focus`]) needs to know about the
//! character sheet and the inventory window: their targets, the turns of
//! their pages, the options of an item, and where a drag with the gamepad
//! ends.

use bevy::prelude::*;
use flash_hud::Value;
use flash_hud::hsl_enums as con;
use flash_hud::panels::ItemEntry;

use super::super::inventory_ui::{PlayerInventory, slot_matches};
use super::super::retail_ui::HEADING;
use super::super::vendor::VendorSession;
use super::super::{Feed, Overlay, Slot};
use super::data::{self, TreePlaces};
use super::draw::View;
use super::{Action, List, SheetState, Side, Tab, Which, bag_item, layout, number, send};
use crate::menu_focus::{
    Dir, Label, Layer, MenuAct, MenuFocus, MenuPointer, MenuPress, MenuScroll, MenuTarget,
    MenuTargets, MenuWindows, Neighbour, OpenWindow, TargetId, TargetKey, WindowTraits,
};

/// The list of the Sort By box. The focus goes into it while it is open.
pub(super) const SORT_ID: &str = "openhero_sheet_sort";

/// The quickbar as a window of the menu focus. It is of `Layer::Passive`, and
/// its slots are targets `bar/1`, `bar/2` and so on, which only take a drop.
pub(crate) const QUICKBAR_ID: &str = "quickbar";
const QUICKBAR_LIST: &str = "bar";
/// How many slots Put on quickbar offers: those of the main bar.
const MAIN_BAR_SLOTS: usize = 12;

/// The column of a tree row's ability on the right, after the three others.
pub(super) const TREE_RIGHT: usize = 3;

/// How far the right stick turns the character in a second, in radians, and
/// how many notches of the wheel it zooms by.
const TURN_SPEED: f32 = 2.5;
const ZOOM_SPEED: f32 = 6.0;

/// What the update of the windows takes from the menu focus and gives to it.
/// Nothing of it has to exist, and the windows then only know the mouse.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct Menus<'w, 's> {
    pub(super) pointer: Option<Res<'w, MenuPointer>>,
    pub(super) focus: Option<ResMut<'w, MenuFocus>>,
    targets: Option<ResMut<'w, MenuTargets>>,
    windows: Option<ResMut<'w, MenuWindows>>,
    pub(super) presses: MessageReader<'w, 's, MenuPress>,
    pub(super) scrolls: MessageReader<'w, 's, MenuScroll>,
    time: Res<'w, Time<Real>>,
}

impl Menus<'_, '_> {
    /// The gamepad has the pointer.
    pub(super) fn is_pad(&self) -> bool {
        self.pointer.as_deref().is_some_and(MenuPointer::is_pad)
    }

    /// The gamepad has the pointer, and it stands on a target.
    pub(super) fn is_on_target(&self) -> bool {
        self.pointer
            .as_deref()
            .is_some_and(|p| p.is_pad() && p.free().is_none())
    }

    pub(super) fn is_carrying(&self) -> bool {
        self.pointer
            .as_deref()
            .is_some_and(MenuPointer::is_carrying)
    }

    fn has_window(&self, id: &str) -> bool {
        self.focus
            .as_deref()
            .and_then(MenuFocus::window)
            .is_some_and(|w| *w == *id)
    }

    /// The focus is in this window, and not in a list or question over it.
    pub(super) fn is_in(&self, which: Which) -> bool {
        self.is_on_target() && self.has_window(which.id())
    }

    /// The pointer stands on something of another window that lies over this
    /// one, such as the list of options. A press there is not for this window.
    pub(super) fn is_elsewhere(&self, which: Which) -> bool {
        self.is_on_target()
            && !self.is_carrying()
            && !self.has_window(which.id())
            && !self.has_window(SORT_ID)
    }

    /// Whether the on-screen keyboard is up. Its clicks must not end the
    /// typing they are for.
    pub(super) fn keyboard_open(&self) -> bool {
        let top = self.windows.as_deref().and_then(MenuWindows::top);
        top.is_some_and(|w| w.layer == Layer::Keyboard)
    }

    /// Moves the focus to a target of the window, if the gamepad has it.
    pub(super) fn go_to(&mut self, which: Which, id: TargetId) {
        if self.is_pad()
            && let Some(focus) = self.focus.as_deref_mut()
        {
            focus.go_to(TargetKey {
                window: which.id().into(),
                id,
            });
        }
    }

    /// Opens or closes the list of the Sort By box for the focus.
    pub(super) fn show_sort_list(&mut self, open: bool) {
        let Some(windows) = self.windows.as_deref_mut() else {
            return;
        };
        if open {
            windows.open(OpenWindow::new(SORT_ID).layer(Layer::List));
        } else {
            windows.close(SORT_ID);
        }
    }

    /// Tells how the window behaves on the page it shows now.
    pub(super) fn set_traits(&mut self, which: Which, traits: WindowTraits) {
        if let Some(targets) = self.targets.as_deref_mut() {
            targets.set_traits(which.id(), traits);
        }
    }

    /// Where a drag ends whose button is up now.
    pub(super) fn landing(&self, began_with_pad: bool) -> Landing {
        let pointer = self.pointer.as_deref();
        let device = if self.is_on_target() {
            Device::Target
        } else {
            Device::Free
        };
        landing(
            began_with_pad == self.is_pad(),
            pointer.is_some_and(MenuPointer::was_cancelled),
            device,
            self.focus.as_deref().and_then(MenuFocus::target),
        )
    }

    /// How far the right stick turns the character, and how far it zooms.
    pub(super) fn view_moves(&self) -> Option<Action> {
        if !self.is_on_target() {
            return None;
        }
        let stick = self.pointer.as_deref()?.stick();
        let seconds = self.time.delta_secs().min(0.1);
        if stick == Vec2::ZERO {
            None
        } else if stick.x.abs() > stick.y.abs() {
            Some(Action::Turn(stick.x * TURN_SPEED * seconds))
        } else {
            Some(Action::Zoom(stick.y * ZOOM_SPEED * seconds))
        }
    }
}

/// What holds the pointer when a drag ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Device {
    /// The gamepad, on a target.
    Target,
    /// The mouse, or the gamepad's free pointer.
    Free,
}

/// Where a dragged icon goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Landing {
    /// Back to where it came from.
    Back,
    /// Into this slot of the quickbar, counted from 1.
    Quickbar(u32),
    /// On what is under the pointer. With `world`, nothing there is the
    /// world, where the game asks whether to destroy the item.
    Here { world: bool },
}

/// Where a drag ends. `same_device` is false when the mouse and the gamepad
/// took turns during the drag. The button is then up because the other device
/// does not hold it, and not because the player let go of the item.
pub(super) fn landing(
    same_device: bool,
    cancelled: bool,
    device: Device,
    focus: Option<&TargetKey>,
) -> Landing {
    if cancelled || !same_device {
        return Landing::Back;
    }
    match device {
        Device::Free => Landing::Here { world: true },
        Device::Target => match focus.and_then(quickbar_slot) {
            Some(slot) => Landing::Quickbar(slot),
            None => Landing::Here { world: false },
        },
    }
}

/// The quickbar slot a target stands for, counted from 1.
pub(super) fn quickbar_slot(key: &TargetKey) -> Option<u32> {
    if key.window != *QUICKBAR_ID {
        return None;
    }
    number_in(&key.id, QUICKBAR_LIST)
}

/// The number of a target in a list, such as 12 for `bag/12`.
fn number_in(id: &TargetId, list: &str) -> Option<u32> {
    let rest = id.as_str().strip_prefix(list)?.strip_prefix('/')?;
    rest.parse().ok()
}

impl Tab {
    const ALL: [Tab; 5] = [
        Tab::Gear,
        Tab::Outfitter,
        Tab::Styles,
        Tab::Loadouts,
        Tab::Companion,
    ];

    fn name(self) -> &'static str {
        match self {
            Tab::Gear => "gear",
            Tab::Outfitter => "outfitter",
            Tab::Styles => "styles",
            Tab::Loadouts => "loadouts",
            Tab::Companion => "companion",
        }
    }

    /// The tab shows the character, whom the right stick can turn.
    pub(super) fn has_preview(self) -> bool {
        matches!(self, Tab::Gear | Tab::Outfitter | Tab::Styles)
    }
}

impl Side {
    const ALL: [Side; 3] = [Side::Bag, Side::Missions, Side::Currency];

    fn name(self) -> &'static str {
        match self {
            Side::Bag => "bag",
            Side::Missions => "missions",
            Side::Currency => "currency",
        }
    }
}

impl List {
    const ALL: [List; 6] = [
        List::Bag,
        List::Missions,
        List::Currency,
        List::Outfits,
        List::Abilities,
        List::Details,
    ];

    /// The name of the list for the menu focus.
    pub(super) fn name(self) -> &'static str {
        match self {
            List::Bag => "bag",
            List::Missions => "mission",
            List::Currency => "currency",
            List::Outfits => "outfit",
            List::Abilities => "ability",
            List::Details => "details",
        }
    }

    pub(super) fn named(name: &str) -> Option<List> {
        Self::ALL.into_iter().find(|l| l.name() == name)
    }
}

/// The page the window shows. The focus remembers its place on each one.
pub(super) fn page(state: &SheetState) -> String {
    let side = state.side.name();
    if state.which == Which::Inventory {
        return side.to_string();
    }
    let side = match (state.tab, state.ability_list) {
        (Tab::Styles, true) => "abilities",
        (Tab::Styles, false) => "tree",
        _ => side,
    };
    format!("{}/{side}", state.tab.name())
}

/// The one after `now`, or before it. It stops at both ends.
fn turned<T: Copy + PartialEq>(all: &[T], now: T, by: i32) -> Option<T> {
    let at = all.iter().position(|t| *t == now)?;
    let next = at.checked_add_signed(by.signum() as isize)?;
    all.get(next).copied()
}

/// What a bumper or a trigger does. The bumpers turn the tabs of the character
/// sheet and the triggers those of the panel on its right. The inventory
/// window has only that panel, so there both turn it.
pub(super) fn turn(state: &SheetState, act: MenuAct, companion: bool) -> Option<Action> {
    let by = match act {
        MenuAct::Tab(by) if state.which == Which::Character => {
            let tabs = &Tab::ALL[..if companion { 5 } else { 4 }];
            return turned(tabs, state.tab, by).map(Action::Tab);
        }
        MenuAct::Tab(by) | MenuAct::Page(by) => by,
        _ => return None,
    };
    if state.which == Which::Character && state.tab == Tab::Styles {
        turned(&[false, true], state.ability_list, by).map(Action::AbilityList)
    } else {
        turned(&Side::ALL, state.side, by).map(Action::Side)
    }
}

/// The part of the equipment a slot belongs to, as the headings name them.
pub(super) fn gear_list(slot: u8) -> &'static str {
    match slot {
        7 | 8 => "weapons",
        4 | 9..=14 => "armor",
        _ => "accessories",
    }
}

/// The place in the ability tree that the D-pad reaches from `(row, column)`.
/// Up and down go to the next row that has something, and there to the closest
/// column. The column on the right is a column of its own. `None` leaves it to
/// the search.
pub(super) fn tree_neighbour(
    rows: &[TreePlaces],
    (row, column): (usize, usize),
    dir: Dir,
) -> Option<(usize, usize)> {
    let has = |r: usize, c: usize| {
        rows[r]
            .columns
            .get(c)
            .map_or(rows[r].right.is_some(), Option::is_some)
    };
    let closest = |r: usize| {
        (0..TREE_RIGHT)
            .filter(|c| has(r, *c))
            .min_by_key(|c| c.abs_diff(column))
    };
    let step = |r: usize| {
        if column == TREE_RIGHT {
            has(r, TREE_RIGHT).then_some((r, TREE_RIGHT))
        } else {
            closest(r).map(|c| (r, c))
        }
    };
    match dir {
        Dir::Left => (0..column).rev().find(|c| has(row, *c)).map(|c| (row, c)),
        Dir::Right => (column + 1..=TREE_RIGHT)
            .find(|c| has(row, *c))
            .map(|c| (row, c)),
        Dir::Up => (0..row).rev().find_map(step),
        Dir::Down => (row + 1..rows.len()).find_map(step),
    }
}

fn tree_id((row, column): (usize, usize)) -> TargetId {
    TargetId::of("tree", format_args!("{row}-{column}"))
}

pub(super) fn sort_target(order: u32) -> MenuTarget {
    let target = MenuTarget::new(SORT_ID, TargetId::of("sort", order))
        .in_list("sort")
        .click("Sort");
    if order == 0 { target.first() } else { target }
}

impl View<'_> {
    pub(super) fn window(&self) -> &'static str {
        self.state.which.id()
    }

    /// The Details list is on the screen.
    pub(super) fn shows_details(&self) -> bool {
        self.state.which == Which::Character
            && self.state.tab == Tab::Gear
            && self.state.details
            && self.inputs.is_some()
    }

    /// What a tooltip says about the mouse, or nothing while the gamepad is in
    /// use. The hint bar names the gamepad's buttons.
    pub(super) fn mouse_hint(&self, hint: &'static str) -> &'static str {
        if self.pad { "" } else { hint }
    }

    fn new_target(&self, id: impl Into<TargetId>) -> MenuTarget {
        MenuTarget::new(self.window(), id)
    }

    fn listed(&self, list: &str, item: impl std::fmt::Display) -> MenuTarget {
        self.new_target(TargetId::of(list, item)).in_list(list)
    }

    /// The focus starts at this target when the page opens. `side` says that
    /// it is in the panel on the right, where the focus starts after that
    /// panel was turned.
    fn start(&self, target: MenuTarget, side: bool, here: bool) -> MenuTarget {
        let on_side = self.state.which == Which::Inventory || self.state.land_side;
        if here && side == on_side {
            target.first()
        } else {
            target
        }
    }

    pub(super) fn button_in(
        &self,
        list: &str,
        item: impl std::fmt::Display,
        label: &'static str,
    ) -> MenuTarget {
        self.new_target(TargetId::of(list, item)).click(label)
    }

    pub(super) fn missing_target(&self, what: &str) -> MenuTarget {
        self.new_target(TargetId::of("missing", what)).no_click()
    }

    pub(super) fn number_target(&self, number: u8) -> MenuTarget {
        self.new_target(TargetId::of("number", number)).no_click()
    }

    /// The target of a part that stands for its action alone.
    pub(super) fn target(&self, action: Action) -> Option<MenuTarget> {
        Some(match action {
            Action::Tab(tab) => {
                let target = self.listed("tab", tab.name()).click("Open");
                // Until the game's records are read there is nothing else.
                let waits = tab == Tab::Styles
                    && self.state.tab == Tab::Styles
                    && self.state.styles().is_none();
                self.start(target, false, waits)
            }
            Action::Side(side) => {
                let empty = match side {
                    Side::Bag => false,
                    Side::Missions => self.mission_items.is_empty(),
                    Side::Currency => self.money.is_empty(),
                };
                let target = self.listed("side", side.name()).click("Open");
                self.start(target, true, side == self.state.side && empty)
            }
            Action::AbilityList(on) => self
                .listed("side", if on { "abilities" } else { "tree" })
                .click("Open"),
            Action::OutfitName(id) => self.button_in("outfit_name", id, "Rename").text(),
            Action::LoadoutName(slot) => self.button_in("loadout_name", slot, "Rename").text(),
            Action::Search => self.new_target("search").click("Search").text(),
            Action::ShowGear => self.new_target("show_gear").click("Show gear or outfit"),
            Action::Corruption => self
                .new_target("corruption")
                .click("Show or hide corruption"),
            Action::Missing(what) => self.missing_target(what),
            _ => return None,
        })
    }

    pub(super) fn icon_target(&self, action: Action) -> Option<MenuTarget> {
        let (id, label) = match action {
            // The tab itself has the other name.
            Action::Tab(_) => ("loadout_button", "Open loadouts"),
            Action::Details => {
                let close = self.listed("details", "close").click("Close");
                return Some(close.own_cancel());
            }
            Action::Zoom(by) if by < 0.0 => ("zoom_out", "Zoom out"),
            Action::Zoom(_) => ("zoom_in", "Zoom in"),
            Action::Turn(by) if by < 0.0 => ("turn_left", "Turn left"),
            Action::Turn(_) => ("turn_right", "Turn right"),
            Action::Weapon => ("weapon", "Draw or put away weapon"),
            Action::ResetView => ("reset_view", "Reset view"),
            Action::Helmet => {
                let head = match self.state.tab {
                    Tab::Outfitter => TargetId::of("look", 1),
                    _ => TargetId::of("gear", con::EQUIP_SLOT_HEAD),
                };
                let target = self.new_target("helmet").click("Show or hide head slot");
                return Some(target.neighbour(Dir::Left, Neighbour::To(head)));
            }
            Action::Unify => ("unify", "Unify colors"),
            _ => return self.target(action),
        };
        Some(self.new_target(id).click(label))
    }

    pub(super) fn button_target(&self, action: Action) -> Option<MenuTarget> {
        let (id, label) = match action {
            Action::Details => ("details_button", "Open or close details"),
            Action::Apply => ("apply", "Apply"),
            Action::Discard => ("discard", "Discard"),
            // The row of the loadout has the other name.
            Action::Loadout(_) => ("activate", "Activate"),
            Action::Style(id) => {
                return Some(self.listed("style", id).click("Choose"));
            }
            Action::Role(role) => {
                let target = self.listed("role", role).click("Set role");
                let on = self.companion.role;
                let here = role == on || (role == 2 && !(2..=4).contains(&on));
                return Some(self.start(target, false, here));
            }
            _ => return self.target(action),
        };
        Some(self.new_target(id).click(label))
    }

    /// The target of a slot with an item. The slots of the ability tree and
    /// the companion get theirs where they are drawn.
    pub(super) fn slot_target(&self, action: Action) -> Option<MenuTarget> {
        let of_item =
            |target: MenuTarget, item: Option<&ItemEntry>, use_it: Option<&'static str>| {
                let target = target.no_click();
                match (item, use_it) {
                    (None, _) => target,
                    (Some(_), None) => target.drag().options("Options"),
                    (Some(_), Some(label)) => target.drag().options("Options").second(label),
                }
            };
        Some(match action {
            Action::Bag(slot) => {
                let item = bag_item(self.inventory, slot);
                let label = item.and_then(|i| use_label(i, self.inventory, self.vendor));
                let first = self.state.first(List::Bag) * layout::BAG_COLUMNS;
                let here = slot as usize == first + 1;
                self.start(of_item(self.listed("bag", slot), item, label), true, here)
            }
            Action::Gear(slot) => {
                let item = self.inventory.equipped[usize::from(slot) - 1].as_ref();
                let target = self
                    .new_target(TargetId::of("gear", slot))
                    .in_list(gear_list(slot));
                // The button beside the head slot stands apart from the rows, so
                // the search alone would pass it by.
                let target = if slot == con::EQUIP_SLOT_HEAD && self.state.tab == Tab::Gear {
                    target.neighbour(Dir::Right, Neighbour::To("helmet".into()))
                } else {
                    target
                };
                let here = slot == con::EQUIP_SLOT_MAIN_HAND && self.state.tab == Tab::Gear;
                self.start(of_item(target, item, Some("Take off")), false, here)
            }
            // A mission item can only be destroyed, which its options offer.
            // There is no place for the gamepad to drop it on.
            Action::Mission(id) => {
                let here = self.mission_items.first().is_some_and(|i| i.id == id);
                let target = self.listed("mission", id).no_click().options("Options");
                self.start(target, true, here)
            }
            Action::OutfitSlot(slot) => {
                let list = if matches!(slot, 8 | 9) {
                    "weapons"
                } else {
                    "armor"
                };
                let target = self
                    .new_target(TargetId::of("look", slot))
                    .in_list(list)
                    .no_click();
                // Two buttons stand apart from the rows, so the search alone
                // would pass them by.
                let target = match slot {
                    1 => target.neighbour(Dir::Right, Neighbour::To("helmet".into())),
                    8 => {
                        let below = TargetId::of("missing", "Weapon Mods");
                        target.neighbour(Dir::Down, Neighbour::To(below))
                    }
                    _ => target,
                };
                let stamps = self.outfits.shown_stamps();
                if stamps.is_some_and(|s| s[usize::from(slot) - 1].is_some()) {
                    target.second("Remove look")
                } else {
                    target
                }
            }
            _ => return None,
        })
    }

    pub(super) fn outfit_target(&self, id: u32, locked: bool) -> MenuTarget {
        let label = if locked { "Buy outfit" } else { "Wear" };
        let target = self.listed("outfit", id).click(label);
        let here = id == self.outfits.active.max(1);
        self.start(target, false, here)
    }

    /// A style or a discipline in use stays a target, so that the focus is
    /// still on it after it was chosen.
    fn choice_target(&self, list: &str, id: u64, active: bool) -> MenuTarget {
        let target = self.listed(list, id);
        if active {
            target.no_click()
        } else {
            target.click("Choose")
        }
    }

    pub(super) fn style_target(&self, id: u64, active: bool) -> MenuTarget {
        self.start(self.choice_target("style", id, active), false, active)
    }

    pub(super) fn discipline_target(&self, id: u64, active: bool) -> MenuTarget {
        self.choice_target("discipline", id, active)
    }

    /// A place of the ability tree. `choice` says that the player can pick it.
    pub(super) fn tree_target(
        &self,
        rows: &[TreePlaces],
        place: (usize, usize),
        choice: bool,
    ) -> MenuTarget {
        let mut target = self.new_target(tree_id(place)).in_list("tree");
        target = if choice {
            target.click("Choose")
        } else {
            target.no_click()
        };
        for dir in Dir::ALL {
            if let Some(next) = tree_neighbour(rows, place, dir) {
                target = target.neighbour(dir, Neighbour::To(tree_id(next)));
            }
        }
        let first = rows.iter().enumerate().find_map(|(row, places)| {
            let column = places.columns.iter().position(Option::is_some);
            column
                .or(places.right.map(|_| TREE_RIGHT))
                .map(|column| (row, column))
        });
        self.start(target, true, first == Some(place))
    }

    pub(super) fn ability_target(&self, slot: &Slot, here: bool) -> MenuTarget {
        let target = self.listed("ability", slot.id).no_click();
        let target = if slot.ability.is_passive {
            target
        } else {
            target.drag().options("Options")
        };
        self.start(target, true, here)
    }

    pub(super) fn loadout_target(&self, slot: u8, saved: bool, open: bool) -> MenuTarget {
        let target = self.listed("loadout", slot);
        let target = match (saved, open) {
            (true, _) if self.state.loadout == slot => target.click("Activate"),
            (true, _) => target.click("Select"),
            (false, true) => target.click("New loadout"),
            (false, false) => target.no_click(),
        };
        self.start(target, false, slot == self.loadouts.active_loadout.max(1))
    }

    /// A row that only tells something. It is a target so that the list
    /// scrolls with the focus.
    pub(super) fn row_target(&self, list: &str, id: u32, here: bool) -> MenuTarget {
        self.start(self.listed(list, id).no_click(), true, here)
    }

    /// B closes the Details list before the window.
    pub(super) fn detail_target(&self, row: usize) -> MenuTarget {
        self.listed("details", row).no_click().own_cancel()
    }
}

/// The mouse position for which [`super::kit::place_tip`] puts a tooltip at a
/// corner of the target. The tooltip then covers neither the target nor the
/// slots beside, over and under it. Both places are in the units of `screen`.
pub(super) fn tip_point(target: Rect, screen: Vec2) -> Vec2 {
    /// The gap that `place_tip` leaves beside the mouse, less 2 pixels that
    /// stay free beside the target.
    const GAP: f32 = 14.0;
    let along = |min: f32, max: f32, screen: f32| {
        let half = screen * 0.5;
        // `place_tip` picks the side by the mouse, so that must stay on the
        // half of the screen that the target is on.
        if (min + max) * 0.5 < half {
            (max - GAP).min(half - 0.5)
        } else {
            (min + GAP).max(half)
        }
    };
    Vec2::new(
        along(target.min.x, target.max.x, screen.x),
        along(target.min.y, target.max.y, screen.y),
    )
}

/// What a right click does with an item of the bag, if it does anything.
pub(super) fn use_label(
    item: &ItemEntry,
    inventory: &PlayerInventory,
    vendor: bool,
) -> Option<&'static str> {
    let is_gift = || {
        inventory.item_records.get(&item.id).is_some_and(|record| {
            let record = record.to_ascii_lowercase();
            record.starts_with("itm.gift.") || record.starts_with("itm.comp.gift.")
        })
    };
    if vendor {
        Some("Sell")
    } else if is_gift() {
        Some("Give to companion")
    } else if item.is_consumable {
        // The level does not matter for whether it has a use.
        inventory.peek_consumable(item.id, 1, None).map(|_| "Use")
    } else if item.equip_slot.is_some() && inventory.unmet(item).is_empty() {
        Some("Equip")
    } else {
        None
    }
}

/// What the character wears where `item` would go.
fn worn_like<'a>(
    item: &'a ItemEntry,
    inventory: &'a PlayerInventory,
) -> impl Iterator<Item = &'a ItemEntry> {
    let worn = inventory.equipped.iter().enumerate();
    worn.filter_map(move |(place, worn)| {
        slot_matches(item.equip_slot?, place as u8 + 1)
            .then_some(worn.as_ref())
            .flatten()
    })
}

/// What Compare adds to the tooltip of an item: the worn items in its place.
pub(super) fn worn_lines(item: &ItemEntry, inventory: &PlayerInventory) -> Vec<(String, Color)> {
    let mut lines = Vec::new();
    for worn in worn_like(item, inventory) {
        let tip = data::item_tip(worn, inventory, "");
        lines.push(("Worn now:".to_string(), HEADING));
        lines.push((tip.title, tip.colour));
        lines.extend(tip.lines);
    }
    lines
}

// --- The list of options --------------------------------------------------

/// One choice in the list that Y opens.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum RowOption {
    /// The right click on the item with this id.
    Use(u32),
    /// Shows the worn item beside the item with this id.
    Compare(u32),
    /// Asks whether to destroy an item. `from` is SWTOR's name for its panel.
    Destroy { id: u32, from: u32 },
    /// Asks for the quickbar slot of an ability.
    PutOnQuickbar(u32),
    /// Puts an ability into a quickbar slot, counted from 1.
    QuickbarSlot { ability: u32, slot: u32 },
}

/// The options a target has now, in the order to show them. The list is empty
/// for a target without options.
pub(crate) fn options_for(
    target: &TargetId,
    inventory: &PlayerInventory,
    bar: &[Slot],
    vendor: bool,
) -> Vec<(Label, RowOption)> {
    let mut out: Vec<(Label, RowOption)> = Vec::new();
    if let Some(item) = number_in(target, "bag").and_then(|slot| bag_item(inventory, slot)) {
        if let Some(label) = use_label(item, inventory, vendor) {
            out.push((label.into(), RowOption::Use(item.id)));
        }
        if worn_like(item, inventory).next().is_some() {
            out.push(("Compare".into(), RowOption::Compare(item.id)));
        }
        let from = con::CON_DRAGGER_INVENTORY;
        out.push(("Destroy".into(), RowOption::Destroy { id: item.id, from }));
    } else if let Some(item) = number_in(target, "gear")
        .and_then(|slot| inventory.equipped.get(slot.checked_sub(1)? as usize))
        .and_then(Option::as_ref)
    {
        if inventory.first_free().is_some() {
            out.push(("Take off".into(), RowOption::Use(item.id)));
        }
        let from = con::CON_DRAGGER_PLAYER_EQUIPMENT;
        out.push(("Destroy".into(), RowOption::Destroy { id: item.id, from }));
    } else if let Some(id) = number_in(target, "mission") {
        let from = con::CON_DRAGGER_INVENTORY_QUEST;
        out.push(("Destroy".into(), RowOption::Destroy { id, from }));
    } else if let Some(id) = number_in(target, "ability")
        && bar.iter().any(|s| s.id == id && !s.ability.is_passive)
    {
        out.push(("Put on quickbar".into(), RowOption::PutOnQuickbar(id)));
    }
    out
}

/// The quickbar slots an ability can go to, with what each one holds.
pub(super) fn quickbar_choices(ability: u32, bar: &[Slot]) -> Vec<(Label, RowOption)> {
    let slots = bar.iter().take(MAIN_BAR_SLOTS).zip(1u32..);
    slots
        .filter(|(held, _)| held.id != ability)
        .map(|(held, slot)| {
            let name = match held.ability.name.as_str() {
                "" => "empty",
                name => name,
            };
            let label = format!("Slot {slot}, {name}");
            (label.into(), RowOption::QuickbarSlot { ability, slot })
        })
        .collect()
}

/// The commands an option sends. They are those that the mouse causes, so the
/// rules for them stay in one place.
pub(super) fn commands_of(option: &RowOption) -> Vec<(&'static str, Vec<Value>)> {
    let drag = |id: u32, from: u32, to: Value, panel: u32| {
        vec![
            ("cmdDragIconBegin", vec![number(id), number(from)]),
            ("cmdDragIconEnd", vec![to, number(panel)]),
        ]
    };
    match *option {
        RowOption::Use(id) => vec![(
            "cmdUseItem",
            vec![number(id), Value::Bool(false), Value::Bool(false)],
        )],
        RowOption::Destroy { id, from } => drag(id, from, number(-1.0), con::CON_DRAGGER_DESTROY),
        RowOption::QuickbarSlot { ability, slot } => drag(
            ability,
            con::CON_DRAGGER_ABILITY_PANEL,
            number(slot),
            con::CON_DRAGGER_QUICKBAR,
        ),
        RowOption::Compare(_) | RowOption::PutOnQuickbar(_) => Vec::new(),
    }
}

/// Does what an option says. The answer is a further list to choose from, and
/// it is empty when the option is done.
pub(crate) fn perform(
    option: RowOption,
    bar: &[Slot],
    state: &mut SheetState,
    o: &mut Overlay,
) -> Vec<(Label, RowOption)> {
    for (name, args) in commands_of(&option) {
        send(o, name, args);
    }
    match option {
        RowOption::PutOnQuickbar(ability) => return quickbar_choices(ability, bar),
        RowOption::Compare(id) => {
            state.compare = (state.compare != Some(id)).then_some(id);
        }
        _ => {}
    }
    Vec::new()
}

/// Everything the shared list of options needs for these windows, as one
/// system parameter.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct SheetOptions<'w> {
    state: ResMut<'w, SheetState>,
    overlay: Option<ResMut<'w, Overlay>>,
    inventory: Res<'w, PlayerInventory>,
    feed: Res<'w, Feed>,
    vendor: Option<Res<'w, VendorSession>>,
}

impl SheetOptions<'_> {
    /// The options of a target, or nothing for a target of another window.
    pub(crate) fn of(&self, target: &TargetKey) -> Vec<(Label, RowOption)> {
        if !super::IDS.iter().any(|id| target.window == **id) {
            return Vec::new();
        }
        let vendor = self.vendor.as_deref().is_some_and(|v| v.open);
        options_for(&target.id, &self.inventory, &self.feed.bar, vendor)
    }

    /// See [`perform`].
    pub(crate) fn choose(&mut self, option: RowOption) -> Vec<(Label, RowOption)> {
        match self.overlay.as_deref_mut() {
            Some(o) => perform(option, &self.feed.bar, &mut self.state, o),
            None => Vec::new(),
        }
    }
}
