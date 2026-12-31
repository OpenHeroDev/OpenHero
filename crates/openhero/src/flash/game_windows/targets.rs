//! What a gamepad can reach in the three windows, and what its buttons do
//! there. The shared menu focus ([`crate::menu_focus`]) moves between these.

use super::super::Slot;
use super::super::vendor::{VENDOR_BUYBACK_ID_BASE, VendorSession};
use super::{Act, Entry, Overlay, Page, Part, Pull, Row, Win, con, number, send, use_row};
use crate::menu_focus::{Axis, Label, MenuTarget, TargetId, TargetKey};

/// The lists of the windows. The search for the next part stays in its list
/// first.
const MENU: &str = "menu";
const TOP: &str = "top";
const PAGES: &str = "pages";
const CHOICES: &str = "choices";
const ABILITIES: &str = "abilities";
const OFFERS: &str = "offers";
const BUYBACK: &str = "buyback";
const REPAIR: &str = "repair";

/// How many slots of the quickbar the options of an ability offer.
const MAIN_BAR_SLOTS: usize = 12;

/// The list that a window's rows are in.
pub(super) fn row_list(win: Win, page: Page) -> &'static str {
    match (win, page) {
        (Win::Escape, _) => MENU,
        (Win::Abilities, _) => ABILITIES,
        (Win::Vendor, Page::Sale) => OFFERS,
        (Win::Vendor, Page::Buyback) => BUYBACK,
        (Win::Vendor, Page::Repair) => REPAIR,
    }
}

/// The entry that has the focus when the Escape menu opens. It must be one
/// that ends nothing.
pub(super) fn escape_start() -> TargetKey {
    TargetKey {
        window: Win::Escape.id().into(),
        id: TargetId::of(MENU, Entry::Preferences.name()),
    }
}

/// A part that is no row and no entry of an open pulldown. A part that does
/// nothing but show a tooltip can be reached too, as with the mouse, and no
/// button has a label there.
pub(super) fn part(Part(win, act): Part) -> Option<MenuTarget> {
    let named = |id: TargetId| MenuTarget::new(win.id(), id);
    Some(match act {
        Act::Menu(entry) => {
            let target = named(TargetId::of(MENU, entry.name()))
                .in_list(MENU)
                .click(entry.label());
            if entry == Entry::Preferences {
                target.first()
            } else {
                target
            }
        }
        Act::Search => named("search".into()).in_list(TOP).click("Type").text(),
        Act::Open(pull) => named(TargetId::of("pulldown", pull.name()))
            .in_list(TOP)
            .click("Open list"),
        Act::Page(page) => named(TargetId::of("page", page.name()))
            .in_list(PAGES)
            .click("Open page"),
        Act::RepairAll => named("repair_all".into()).click("Repair all"),
        Act::SellJunk => named("sell_junk".into()).click("Sell junk"),
        Act::Track => named("track".into()).adjust(Axis::Down),
        Act::Missing(what) => {
            let target = named(TargetId::of("missing", what)).no_click();
            match (win, what) {
                (Win::Escape, _) => target.in_list(MENU),
                (_, "Discipline Filter") => target.in_list(TOP),
                _ => target,
            }
        }
        Act::Block
        | Act::Pick(..)
        | Act::Ability(_)
        | Act::Offer(_)
        | Act::Buyback(_)
        | Act::Repair(_) => return None,
    })
}

/// An entry of an open pulldown, which is a window of its own.
pub(super) fn choice(pull: Pull, n: usize, act: Act, chosen: bool) -> MenuTarget {
    let target = MenuTarget::new(pull.window_id(), TargetId::of(CHOICES, n)).in_list(CHOICES);
    match act {
        Act::Missing(_) => target.no_click(),
        _ if chosen => target.click("Choose").first(),
        _ => target.click("Choose"),
    }
}

pub(super) fn ability_id(slot: &Slot) -> TargetId {
    TargetId::of(ABILITIES, slot.id)
}

/// A passive ability only has its tooltip.
pub(super) fn ability(slot: &Slot, first: bool) -> MenuTarget {
    let target = MenuTarget::new(Win::Abilities.id(), ability_id(slot)).in_list(ABILITIES);
    let target = if slot.ability.is_passive {
        target.no_click()
    } else {
        target.click("Use").second("Use").options("Options").drag()
    };
    if first { target.first() } else { target }
}

pub(super) fn row_id(page: Page, row: &Row) -> TargetId {
    TargetId::of(row_list(Win::Vendor, page), &row.key)
}

/// A row of the vendor window. A left click only begins a drag there, so A
/// has no label of its own. On a repair row, which cannot be dragged, A does
/// the same as X.
pub(super) fn row(page: Page, row: &Row, first: bool) -> MenuTarget {
    let target = MenuTarget::new(Win::Vendor.id(), row_id(page, row))
        .in_list(row_list(Win::Vendor, page))
        .no_click()
        .options("Options");
    let target = match page {
        Page::Sale => target.second("Buy").drag(),
        Page::Buyback => target.second("Buy back").drag(),
        Page::Repair => target.second("Repair"),
    };
    if first { target.first() } else { target }
}

/// What the list of options (Y) can do with a row.
// The shared list of options uses this once it exists.
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RowOption {
    /// Uses an ability, by its number.
    Use(u32),
    /// Asks for a slot of the quickbar for this ability.
    PutOnQuickbar(u32),
    /// Puts an ability on a slot of the quickbar, counted from 1.
    QuickbarSlot {
        ability: u32,
        slot: u32,
    },
    /// Buys an offer, by its number.
    Buy(u32),
    /// Buys an item back, by [`VendorSession::buyback_key`].
    BuyBack(String),
    /// Repairs an item, by its number.
    Repair(u32),
    RepairAll,
}

/// The options of a row of the Abilities window or the vendor window, from
/// top to bottom. Every other part has none. `bar` is the one of
/// [`super::Feed`].
#[allow(dead_code)]
pub(crate) fn options_for(
    target: &TargetId,
    vendor: &VendorSession,
    bar: &[Slot],
) -> Vec<(Label, RowOption)> {
    let Some((list, key)) = target.as_str().split_once('/') else {
        return Vec::new();
    };
    let id = key.parse::<u32>().ok();
    match (list, id) {
        (ABILITIES, Some(id)) if bar.iter().any(|s| s.id == id && !s.ability.is_passive) => vec![
            ("Use".into(), RowOption::Use(id)),
            ("Put on quickbar".into(), RowOption::PutOnQuickbar(id)),
        ],
        (OFFERS, Some(id)) if vendor.find_offer(id).is_some() => {
            vec![("Buy".into(), RowOption::Buy(id))]
        }
        (BUYBACK, _) if vendor.buyback_place(key).is_some() => {
            vec![("Buy back".into(), RowOption::BuyBack(key.to_string()))]
        }
        (REPAIR, Some(id)) if vendor.can_repair => vec![
            ("Repair".into(), RowOption::Repair(id)),
            ("Repair all".into(), RowOption::RepairAll),
        ],
        _ => Vec::new(),
    }
}

/// The slots of the main quickbar, each with what is on it now.
fn quickbar_slots(ability: u32, bar: &[Slot]) -> Vec<(Label, RowOption)> {
    bar.iter()
        .zip(1..)
        .take(MAIN_BAR_SLOTS)
        .map(|(there, slot)| {
            let name = there.ability.name.as_str();
            let label = if there.id == 0 || name.is_empty() {
                format!("Slot {slot}")
            } else {
                format!("Slot {slot}, {name}")
            };
            (label.into(), RowOption::QuickbarSlot { ability, slot })
        })
        .collect()
}

/// Does what an option of [`options_for`] says, with the same commands that
/// the mouse sends. The answer is a list to choose from next. It is empty
/// when the option is done.
#[allow(dead_code)]
pub(crate) fn perform(
    option: &RowOption,
    vendor: &VendorSession,
    bar: &[Slot],
    o: &mut Overlay,
) -> Vec<(Label, RowOption)> {
    match option {
        RowOption::Use(id) => use_row(Act::Ability(*id), false, o),
        RowOption::PutOnQuickbar(id) => return quickbar_slots(*id, bar),
        RowOption::QuickbarSlot { ability, slot } => {
            let from = number(con::CON_DRAGGER_ABILITY_PANEL);
            send(o, "cmdDragIconBegin", vec![number(*ability), from]);
            let to = number(con::CON_DRAGGER_QUICKBAR);
            send(o, "cmdDragIconEnd", vec![number(*slot), to]);
        }
        RowOption::Buy(id) => use_row(Act::Offer(*id), false, o),
        RowOption::BuyBack(key) => {
            // Its place may have changed while the options were open.
            if let Some(n) = vendor.buyback_place(key) {
                use_row(Act::Buyback(VENDOR_BUYBACK_ID_BASE | n as u32), false, o);
            }
        }
        RowOption::Repair(id) => use_row(Act::Repair(*id), false, o),
        RowOption::RepairAll => send(o, "cmdRequestVendorRepairAll", vec![]),
    }
    Vec::new()
}
