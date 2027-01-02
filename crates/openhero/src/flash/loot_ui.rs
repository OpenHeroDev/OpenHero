//! SWTOR's loot window and the inventory's MISSION ITEMS tab.
//!
//! The loot window is `ui_hud`'s `as.UI.Window.LootWindow.LootWindow`
//! (window id `LootWindow`, loads `bwaui_loot_window`, opens at the mouse).
//! The game fills it with `setLootName(name)` and one
//! `onChangedLootSlot(slot, type, ...)` per item (the slot counted from 0,
//! then an icon id's type and its values, as an inventory slot's), then
//! `showLootWindow(show, masterLooter)`: `true` wakes it, `false` puts it to
//! sleep; a master looter's window hides TAKE ALL. Clicking an item sends
//! `cmdUseItem(id, shift, alt)`, TAKE ALL `cmdLootTakeAll()`, and the window
//! closing (its X, Escape, or our `showLootWindow(false)`) `cmdCloseLootWindow()`.
//!
//! Credits are an item of the window like any other. SWTOR has an item record
//! for them ([`CREDITS_RECORD`]), and its window needs at least one item,
//! because it works out its own size from its items. The credits have the first
//! row, and their amount is the item's count. `setGiftBoxMoney` is not used for
//! them. It writes "Received:" and an amount below the items, and by its name
//! that is for gift boxes.
//!
//! SWTOR's script puts the window at the mouse when it has loaded, with the
//! TAKE ALL button under it. With a gamepad the mouse is wherever it was last,
//! often at the edge of the screen. So the movie is told of a place for the
//! mouse before the window opens ([`opens_at`]), and keeps it until the window
//! is on the screen.
//!
//! The MISSION ITEMS tab is `MissionInventoryPanel`, whose data
//! (`MissionInventoryData`, an `InventoryData`) takes `onChangedInventoryQuestSlot`
//! as the bag takes `onChangedInventorySlot`: the slot counted from 1 and an
//! item's values, or the slot and no type to empty it. It shows the items the
//! player's held missions hold ([`swtor_world::quests::Missions::held_items`])
//! whose slot list names the quest container; an item leaves when its
//! mission takes it back or ends.

use std::collections::HashMap;

use bevy::prelude::*;
use flash_hud::Value;
use flash_hud::panels::{ItemEntry, item_slot_tuple};
use play::EntityId;
use swtor_world::currencies::CREDITS_RECORD;

use super::Overlay;
use super::inventory_ui::{PlayerInventory, item_from_record};
use crate::loot::{CorpseLoot, Held, ItemInfo, gui_string, item_info, strings};
use crate::loot_tables::QUALITY_CHEAP;

/// How far from a corpse the window stays open: the interact reach and a
/// little more (estimate of the client's rule).
const KEEP_OPEN_M: f32 = play::interact::DEFAULT_INTERACT_REACH_M + 1.0;
/// The HUD's panels finish loading a little after its first frame.
const SETTLE_SECS: f32 = 3.0;
/// After the inventory opens, its tabs are sent their slots again this long
/// later, once its panels exist to take them.
const TAB_RESEND_SECS: f32 = 0.4;
/// The chat colour of loot lines.
const LOOT_CHAT_COLOUR: u32 = 0x66CCFF;
/// The quality that SWTOR's interface has for currencies
/// (`ITM_QUALITY_CURRENCY`).
const QUALITY_CURRENCY: u32 = 9;
/// Where the loot window opens while the player uses a gamepad or has no mouse
/// cursor, in parts of the screen from its left top corner. It is a little to
/// the right of the character. The TAKE ALL button comes there.
const OPENS_AT: (f64, f64) = (0.62, 0.62);
/// The mouse only counts between these parts of the screen, so that the window
/// opens neither at the top of the screen nor in a corner.
const MOUSE_ACROSS: (f64, f64) = (0.25, 0.75);
const MOUSE_DOWN: (f64, f64) = (0.55, 0.75);
/// How long the movie keeps that place after the window is on the screen.
const PLACE_KEPT: std::time::Duration = std::time::Duration::from_millis(100);
/// What the movie calls the loot window in its list of open windows.
const MOVIE_WINDOW: &str = "LootWindow";
/// How long an open loot window keeps the gamepad and the mouse while it is not
/// on the screen, in seconds. The movie needs a moment to load it every time.
const UNSEEN_LIMIT_SECS: f32 = 1.0;

/// A loot window slot's item id: kept apart from the bag's ids.
fn loot_item_id(corpse: EntityId, slot: usize) -> u32 {
    0x7000_0000 | (corpse.0 & 0xf_ffff) << 4 | (slot as u32 & 0xf)
}

/// A mission item's id in the MISSION ITEMS tab.
fn mission_item_id(item: u64) -> u32 {
    0x6000_0000 | (item as u32 & 0x0fff_ffff)
}

/// A mission item's entry.
fn mission_entry(id: u32, info: &ItemInfo, count: u32) -> ItemEntry {
    ItemEntry {
        id,
        name: info.name.clone(),
        icon: info.icon.clone(),
        quality: info.quality,
        stack_count: count,
        owner_id: super::PLAYER_ID as u32,
        ..Default::default()
    }
}

/// One item's slot values (`item_slot_tuple`'s layout).
#[cfg(test)]
fn slot_args(slot: u8, id: u32, info: &ItemInfo, count: u32) -> Vec<Value> {
    item_slot_tuple(slot, &mission_entry(id, info, count)).to_vec()
}

/// The entry of the credits. Their name, picture and quality are those of
/// SWTOR's item for them, when the install has it.
fn credits_entry(id: u32, item: Option<ItemEntry>, credits: u32) -> ItemEntry {
    let item = item.unwrap_or_default();
    // An item without a name has the last part of its record for one.
    let unnamed = item.name.is_empty() || CREDITS_RECORD.ends_with(&item.name);
    ItemEntry {
        id,
        name: if unnamed { "Credits".into() } else { item.name },
        icon: item.icon,
        quality: if item.quality == 0 {
            QUALITY_CURRENCY
        } else {
            item.quality
        },
        stack_count: credits,
        owner_id: super::PLAYER_ID as u32,
        ..Default::default()
    }
}

/// One row of the loot window.
#[derive(Clone)]
enum Row {
    /// An item, and the body or chest that holds it.
    Item(EntityId, Held),
    /// All the credits, and the bodies or the chest that hold them.
    Credits { amount: u32, from: Vec<EntityId> },
}

/// The place of the mouse for a loot window that opens, in the movie's pixels.
/// `mouse` is where the cursor is, if the player uses it.
fn opens_at(mouse: Option<(f64, f64)>, (width, height): (u32, u32)) -> (f64, f64) {
    let (width, height) = (f64::from(width), f64::from(height));
    match mouse {
        Some((x, y)) => (
            x.clamp(width * MOUSE_ACROSS.0, width * MOUSE_ACROSS.1),
            y.clamp(height * MOUSE_DOWN.0, height * MOUSE_DOWN.1),
        ),
        None => (width * OPENS_AT.0, height * OPENS_AT.1),
    }
}

/// What the loot window shows.
#[derive(Default)]
pub(super) struct Window {
    corpse: Option<EntityId>,
    /// The rows, by slot. A row is emptied when it is taken.
    slots: Vec<Option<Row>>,
    /// For how many seconds the window has been open without being on the
    /// screen.
    unseen_for: f32,
}

impl Window {
    /// Whether the window is open for the gamepad and the mouse. `shown` says
    /// whether the movie has it on the screen now, and `seconds` is the time
    /// since the last call. A window that nobody can see is left out after
    /// [`UNSEEN_LIMIT_SECS`], and it counts again once it shows.
    fn is_usable(&mut self, shown: bool, seconds: f32) -> bool {
        if self.corpse.is_none() {
            return false;
        }
        let was_usable = self.unseen_for < UNSEEN_LIMIT_SECS;
        if shown {
            self.unseen_for = 0.0;
        } else {
            // One long frame says nothing about the movie.
            self.unseen_for += seconds.min(0.1);
        }
        let usable = self.unseen_for < UNSEEN_LIMIT_SECS;
        if was_usable && !usable {
            warn!(
                "loot window: it is open, but SWTOR's interface does not show it. The game has the gamepad until it does."
            );
        }
        usable
    }
}

/// The loot window's and the MISSION ITEMS tab's state between frames.
#[derive(Default)]
pub(super) struct State {
    /// Mission items' looks, by record id.
    items: HashMap<u64, ItemInfo>,
    /// Estimated items' entries, by record.
    gear: HashMap<String, Option<ItemEntry>>,
    window: Window,
    tab: Option<Vec<(u64, i64)>>,
    shown_for: f32,
    resend_at: Option<f32>,
    inventory_was_open: bool,
}

fn loot_target_name(g: &crate::Game, loot: &CorpseLoot, id: EntityId) -> String {
    g.foe_names
        .get(&id)
        .cloned()
        .or_else(|| {
            loot.chests
                .get(&id)
                .and_then(|interactable_id| {
                    g.interactables.iter().find(|i| i.id == *interactable_id)
                })
                .map(|i| i.name.clone())
        })
        .unwrap_or_else(|| format!("#{}", id.0))
}

fn loot_target_position(g: &crate::Game, loot: &CorpseLoot, id: EntityId) -> Option<Vec3> {
    g.world
        .unit(id)
        .map(|c| crate::to_bevy(c.position))
        .or_else(|| {
            loot.chests
                .get(&id)
                .and_then(|interactable_id| {
                    g.interactables.iter().find(|i| i.id == *interactable_id)
                })
                .map(|i| Vec3::from(i.position))
        })
}

fn is_loot_target_far(g: &crate::Game, loot: &CorpseLoot, id: EntityId) -> bool {
    match (
        loot_target_position(g, loot, id),
        g.world.unit(crate::PLAYER),
    ) {
        (Some(target_pos), Some(p)) => {
            target_pos.distance(crate::to_bevy(p.position)) > KEEP_OPEN_M
        }
        _ => true,
    }
}

fn chat(o: &Overlay, text: String) {
    o.thread.invoke(
        "addChatMessage",
        vec![
            Value::Number(0.0),
            Value::Number(f64::from(LOOT_CHAT_COLOUR)),
            Value::String(text),
        ],
    );
}

/// Gives the player the credits of these bodies, or of a chest, and says in the
/// chat how many there were.
fn receive_credits(
    o: &Overlay,
    g: &mut crate::Game,
    loot: &mut CorpseLoot,
    taxis: Option<&mut crate::taxi::Taxis>,
    from: &[EntityId],
) {
    let mut credits = 0u32;
    for &body in from {
        credits = credits.saturating_add(crate::loot::take_credits(g, loot, body));
        crate::loot::settle(g, loot, body);
    }
    if credits == 0 {
        return;
    }
    if let Some(t) = taxis {
        t.set_credits(t.credits() + i64::from(credits));
    }
    chat(o, received_credits(credits));
}

/// The chat line for credits the player took.
fn received_credits(credits: u32) -> String {
    let amount = crate::taxi::credits_text(i64::from(credits));
    let unit = if credits == 1 { "credit" } else { "credits" };
    format!("Received: {amount} {unit}")
}

/// Opens, fills and answers the loot window, and keeps the MISSION ITEMS tab
/// up to date.
#[allow(clippy::too_many_arguments)]
pub(super) fn sync(
    overlay: Option<ResMut<Overlay>>,
    mut game: ResMut<crate::Game>,
    mut index: ResMut<crate::QuestIndex>,
    mut loot: ResMut<CorpseLoot>,
    time: Res<Time>,
    install: Option<Res<viewer::SharedInstall>>,
    catalog: Option<Res<viewer::SharedCatalog>>,
    mut inventory: ResMut<PlayerInventory>,
    mut taxis: Option<ResMut<crate::taxi::Taxis>>,
    mut state: Local<State>,
) {
    let Some(mut o) = overlay else { return };
    o.loot_open = false;
    let (Some(install), Some(catalog)) = (install, catalog) else {
        return;
    };
    let state = &mut *state;
    let items = &mut state.items;
    let mut info = |item: u64| {
        items
            .entry(item)
            .or_insert_with(|| item_info(&install.0, &catalog.0, item))
            .clone()
    };
    let gear = &mut state.gear;
    let mut entry = |row: &Row, id: u32, info: &mut dyn FnMut(u64) -> ItemInfo| -> ItemEntry {
        let mut read = |record: &str| {
            gear.entry(record.to_string())
                .or_insert_with(|| item_from_record(&install.0, &catalog.0, record))
                .clone()
        };
        match row {
            Row::Credits { amount, .. } => credits_entry(id, read(CREDITS_RECORD), *amount),
            Row::Item(_, Held::Mission(d)) => mission_entry(id, &info(d.item), 1),
            Row::Item(_, Held::Item(record)) => {
                let mut e = read(record).unwrap_or_else(|| ItemEntry {
                    name: record.rsplit('.').next().unwrap_or(record).to_string(),
                    quality: QUALITY_CHEAP,
                    ..Default::default()
                });
                // Junk names no quality: grey.
                if e.quality == 0 {
                    e.quality = QUALITY_CHEAP;
                }
                e.id = id;
                e.stack_count = 1;
                e.owner_id = super::PLAYER_ID as u32;
                e
            }
        }
    };
    let commands = std::mem::take(&mut o.loot_commands);
    let request = game.loot_request.take();
    let Some(missions) = index.loaded() else {
        return;
    };
    let g = &mut *game;
    let window = &mut state.window;
    super::destroy::process(&o, &install.0, &mut inventory, g, missions);

    // The window's buttons and clicks.
    for (name, id) in commands {
        if let Some(choice_str) = name.strip_prefix("cmdGroupLootSelection:") {
            if let Some(roll_id) = id {
                let choice = match choice_str.parse::<u32>().unwrap_or(0) {
                    2 => crate::loot::RollChoice::Need,
                    1 => crate::loot::RollChoice::Greed,
                    _ => crate::loot::RollChoice::Pass,
                };
                crate::loot::submit_loot_roll(&mut loot, roll_id, crate::PLAYER, choice);
            }
            continue;
        }
        let Some(corpse) = window.corpse else {
            continue;
        };
        let master_looter = loot.loot_mode == crate::loot::LootMode::MasterLooter;
        let wanted: Vec<usize> = match (name.as_str(), id) {
            ("take", Some(id)) => (0..window.slots.len())
                .filter(|&s| loot_item_id(corpse, s) == id)
                .collect(),
            ("cmdLootTakeAll", _) if !master_looter => (0..window.slots.len()).collect(),
            ("cmdCloseLootWindow", _) => {
                // The movie sends this when its own X closed the window. It
                // also comes from Escape and from a gamepad's B, and then the
                // movie still shows the window. The answer to this finds no
                // corpse and ends above.
                o.thread.invoke(
                    "showLootWindow",
                    vec![Value::Bool(false), Value::Bool(false)],
                );
                *window = Window::default();
                o.loot_window_items.clear();
                continue;
            }
            _ => continue,
        };
        for slot in wanted {
            let Some(row) = window.slots[slot].clone() else {
                continue;
            };
            let item = entry(&row, loot_item_id(corpse, slot), &mut info);
            let (source_corpse, held) = match row {
                Row::Item(body, held) => (body, held),
                Row::Credits { from, .. } => {
                    receive_credits(&o, g, &mut loot, taxis.as_deref_mut(), &from);
                    window.slots[slot] = None;
                    o.thread.invoke(
                        "onChangedLootSlot",
                        vec![Value::Number(slot as f64), Value::Null],
                    );
                    continue;
                }
            };
            if let Held::Item(record) = &held {
                if !crate::loot::put_in_bag(&mut inventory, &install.0, &catalog.0, record) {
                    if inventory.first_free().is_some() {
                        warn!("loot: {record} could not be read into the bag");
                    } else {
                        // SWTOR's message for a full bag; the item stays on
                        // the body.
                        let full =
                            gui_string(&install.0, strings::CONTAINER, strings::INVENTORY_FULL)
                                .unwrap_or_else(|| "Your inventory is full!".into());
                        info!("loot: {full} ({} stays)", item.name);
                        chat(&o, full);
                    }
                    continue;
                }
                if let Some(line) = gui_string(&install.0, strings::LOOT, strings::RECEIVED_ITEM) {
                    chat(&o, crate::loot::fill_tokens(&line, &item.name));
                }
            }
            if master_looter {
                let recipient = loot.master_looter.unwrap_or(crate::PLAYER);
                if crate::loot::award_master_loot(
                    g,
                    missions,
                    &mut loot,
                    source_corpse,
                    &held,
                    &item.name,
                    recipient,
                    "Master Looter",
                ) {
                    window.slots[slot] = None;
                    o.thread.invoke(
                        "onChangedLootSlot",
                        vec![Value::Number(slot as f64), Value::Null],
                    );
                }
            } else if crate::loot::take(g, missions, &mut loot, source_corpse, &held, &item.name) {
                window.slots[slot] = None;
                o.thread.invoke(
                    "onChangedLootSlot",
                    vec![Value::Number(slot as f64), Value::Null],
                );
            }
        }
        if name == "cmdLootTakeAll" || window.slots.iter().all(Option::is_none) {
            // TAKE ALL closes the window (what a full bag left stays on
            // the body for another look).
            o.thread.invoke(
                "showLootWindow",
                vec![Value::Bool(false), Value::Bool(false)],
            );
            *window = Window::default();
            o.loot_window_items.clear();
        }
    }

    // A right-click on a corpse in reach opens it (aggregating nearby
    // corpses via Area Loot).
    if let Some(corpse) = request {
        let (targets, held, credits) =
            crate::loot::collect_area_loot(g, &loot, corpse, crate::loot::AREA_LOOT_RADIUS_M);
        let items = held.len();
        let mut rows = Vec::with_capacity(items + 1);
        if credits > 0 {
            let mut from = targets;
            from.retain(|body| loot.credits.contains_key(body));
            rows.push(Row::Credits {
                amount: credits,
                from,
            });
        }
        rows.extend(held.into_iter().map(|(body, held)| Row::Item(body, held)));
        if !rows.is_empty() {
            let name = loot_target_name(g, &loot, corpse);
            let before = window.slots.len();
            let by_pad = g.frame.last_device == input::Device::Gamepad;
            let (x, y) = opens_at(o.cursor.filter(|_| !by_pad), o.size);
            o.thread.place_mouse(x, y);
            o.cursor = Some((x, y));
            o.thread
                .invoke("setLootName", vec![Value::String(name.clone())]);
            o.loot_window_items.clear();
            for (slot, row) in rows.iter().enumerate() {
                let id = loot_item_id(corpse, slot);
                let item = entry(row, id, &mut info);
                if let Row::Item(source_corpse, h) = row
                    && g.world
                        .units
                        .iter()
                        .filter(|u| u.party != 0 && u.alive())
                        .count()
                        > 1
                    && crate::loot::requires_group_roll(&loot, 2, h)
                {
                    let participants = vec![(crate::PLAYER, "Player".into())];
                    let _roll_id = crate::loot::start_loot_roll(
                        &mut loot,
                        *source_corpse,
                        h.clone(),
                        item.name.clone(),
                        participants,
                        g.world.now,
                    );
                }
                let mut args = item_slot_tuple(slot as u8, &item).to_vec();
                args[0] = Value::Number(slot as f64);
                // For an item with a count, the tooltip says how many fit into
                // one slot of the bag. Credits do not go into the bag.
                o.thread.set_item(ItemEntry {
                    stack_count: 1,
                    ..item
                });
                o.thread.invoke("onChangedLootSlot", args);
                o.loot_window_items.push(id);
            }
            for slot in rows.len()..before {
                o.thread.invoke(
                    "onChangedLootSlot",
                    vec![Value::Number(slot as f64), Value::Null],
                );
            }
            o.thread.invoke(
                "showLootWindow",
                vec![
                    Value::Bool(true),
                    Value::Bool(loot.loot_mode == crate::loot::LootMode::MasterLooter),
                ],
            );
            info!("loot window: {name}, {items} item(s), {credits} credits");
            *window = Window {
                corpse: Some(corpse),
                slots: rows.into_iter().map(Some).collect(),
                ..Default::default()
            };
        }
    }

    // Walking away closes it.
    if let Some(corpse) = window.corpse
        && is_loot_target_far(g, &loot, corpse)
    {
        o.thread.invoke(
            "showLootWindow",
            vec![Value::Bool(false), Value::Bool(false)],
        );
        *window = Window::default();
        o.loot_window_items.clear();
    }
    let shown = super::input::movie_shows(&o, MOVIE_WINDOW);
    o.loot_open = window.is_usable(shown, time.delta_secs());
    if o.loot_open && !shown {
        o.synthetic_mouse_until = Some(std::time::Instant::now() + PLACE_KEPT);
    }

    // The MISSION ITEMS tab.
    if !o.shown {
        return;
    }
    state.shown_for += time.delta_secs();
    if state.shown_for < SETTLE_SECS {
        return;
    }
    if o.inventory_open && !state.inventory_was_open {
        state.resend_at = Some(state.shown_for + TAB_RESEND_SECS);
    }
    state.inventory_was_open = o.inventory_open;
    let held_items: Vec<_> = missions
        .held_items(&g.world.quests)
        .into_iter()
        .filter(|h| info(h.item).mission)
        .collect();
    let held: Vec<(u64, i64)> = held_items.iter().map(|h| (h.item, h.count)).collect();
    let resend = state.resend_at.is_some_and(|at| state.shown_for >= at);
    if state.tab.as_ref() == Some(&held) && !resend {
        return;
    }
    if resend {
        state.resend_at = None;
    }
    let before = state.tab.as_ref().map_or(0, Vec::len);
    let mut shown = Vec::with_capacity(held_items.len());
    for (i, h) in held_items.iter().enumerate() {
        let slot = (i + 1) as u8;
        let entry = mission_entry(mission_item_id(h.item), &info(h.item), h.count as u32);
        // Its tooltip, and what a drag of it carries (`destroy`).
        o.thread.set_item(entry.clone());
        super::destroy::remember_mission_item(entry.clone(), h.mission, h.item);
        o.thread.invoke(
            "onChangedInventoryQuestSlot",
            item_slot_tuple(slot, &entry).to_vec(),
        );
        shown.push(entry);
    }
    o.mission_items = shown;
    for slot in held.len()..before {
        o.thread.invoke(
            "onChangedInventoryQuestSlot",
            vec![Value::Number((slot + 1) as f64), Value::Null],
        );
    }
    if state.tab.as_ref() != Some(&held) {
        info!("mission items: {} held", held.len());
    }
    state.tab = Some(held);
}

#[cfg(test)]
mod tests {
    use super::*;

    const BODY: EntityId = EntityId(900);

    fn junk() -> Held {
        Held::Item("itm.loot.global.junk.npctribal.level_002".into())
    }

    /// A game in which the player has just opened a dead enemy at their feet.
    /// The body holds 25 credits and `items`.
    fn opened_body(tag: &str, items: Vec<Held>) -> App {
        let dir = std::env::temp_dir().join(format!("openhero_loot_{tag}_{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Assets")).unwrap();
        let install = tor_vfs::Install::open(&dir).unwrap();
        let _ = std::fs::remove_dir_all(&dir);

        let mut g = crate::new_game(false);
        let feet = g.world.unit(crate::PLAYER).unwrap().position;
        let mut foe = sim::Unit::new(BODY, 100, feet, true);
        foe.hp = 0;
        g.world.units.push(foe);
        g.corpse_loot.insert(BODY, None);
        g.loot_request = Some(BODY);
        let mut loot = CorpseLoot::default();
        loot.credits.insert(BODY, 25);
        if !items.is_empty() {
            loot.corpses.insert(BODY, items);
        }

        let mut app = App::new();
        app.insert_resource(Overlay::fresh(
            flash_hud::HudThread::start(|| Err("headless".into()), 64, 64),
            Handle::default(),
            None,
            (64, 64),
            1.0,
        ))
        .insert_resource(g)
        .insert_resource(loot)
        .insert_resource(crate::QuestIndex {
            missions: Some(swtor_world::quests::Missions::from_list(vec![])),
            ..Default::default()
        })
        .insert_resource(viewer::SharedInstall(install.into()))
        .insert_resource(viewer::SharedCatalog(Default::default()))
        .insert_resource(crate::taxi::Taxis::default())
        .init_resource::<PlayerInventory>()
        .init_resource::<Time>()
        .add_systems(Update, sync);
        app.update();
        app
    }

    /// Whether the loot window has the gamepad.
    fn window_open(app: &App) -> bool {
        app.world().resource::<Overlay>().loot_open
    }

    /// What the movie says when the player uses the window.
    fn say(app: &mut App, command: &str, id: Option<u32>) {
        let mut o = app.world_mut().resource_mut::<Overlay>();
        o.loot_commands.push((command.into(), id));
        app.update();
    }

    fn rows(app: &App) -> Vec<u32> {
        app.world().resource::<Overlay>().loot_window_items.clone()
    }

    fn credits(app: &App) -> i64 {
        app.world().resource::<crate::taxi::Taxis>().credits()
    }

    fn holds_anything(app: &App) -> bool {
        crate::loot::holds_anything(app.world().resource::<CorpseLoot>(), BODY)
    }

    #[test]
    fn the_window_opens_neither_at_the_top_nor_in_a_corner() {
        let size = (1280, 800);
        // The gamepad's player has no mouse.
        assert_eq!(opens_at(None, size), (793.6, 496.0));
        // A mouse in the middle counts as it is.
        assert_eq!(opens_at(Some((500.0, 500.0)), size), (500.0, 500.0));
        for (mouse, at) in [
            ((0.0, 0.0), (320.0, 440.0)),
            ((1280.0, 0.0), (960.0, 440.0)),
            ((0.0, 800.0), (320.0, 600.0)),
            ((1280.0, 800.0), (960.0, 600.0)),
            ((640.0, 10.0), (640.0, 440.0)),
        ] {
            let (x, y) = opens_at(Some(mouse), size);
            assert!(
                (x - at.0).abs() < 1e-6 && (y - at.1).abs() < 1e-6,
                "{mouse:?}"
            );
        }
    }

    #[test]
    fn a_body_s_credits_are_an_item_to_take() {
        for (tag, command) in [("click", "take"), ("all", "cmdLootTakeAll")] {
            let mut app = opened_body(tag, vec![]);
            let before = credits(&app);
            assert!(window_open(&app));
            let [row] = rows(&app)[..] else {
                panic!("the credits are the only row");
            };
            say(&mut app, command, (command == "take").then_some(row));
            assert_eq!(credits(&app), before + 25);
            // The window has nothing more to take, so the game has the
            // gamepad again at once.
            assert!(!window_open(&app));
            assert!(!holds_anything(&app));
            assert!(app.world().resource::<crate::Game>().corpse_loot[&BODY].is_some());
        }
    }

    #[test]
    fn the_window_stays_open_until_all_of_it_is_taken() {
        let mut app = opened_body("both", vec![junk()]);
        let before = credits(&app);
        let [first, second] = rows(&app)[..] else {
            panic!("the credits and the item have a row each");
        };
        assert_ne!(first, second);
        say(&mut app, "take", Some(first));
        assert_eq!(credits(&app), before + 25);
        assert!(window_open(&app) && holds_anything(&app));
    }

    #[test]
    fn what_is_not_taken_stays_on_the_body() {
        let mut app = opened_body("closed", vec![junk()]);
        let before = credits(&app);
        say(&mut app, "cmdCloseLootWindow", None);
        assert!(!window_open(&app));
        assert_eq!(credits(&app), before);
        let loot = app.world().resource::<CorpseLoot>();
        assert_eq!(loot.credits[&BODY], 25);
        assert_eq!(loot.corpses[&BODY], [junk()]);
        assert!(app.world().resource::<crate::Game>().corpse_loot[&BODY].is_none());
    }

    #[test]
    fn a_window_that_nobody_can_see_gives_the_gamepad_back() {
        // No movie runs here, so none shows the window.
        let mut app = opened_body("unseen", vec![]);
        let mut wait = |seconds: f32| {
            for _ in 0..(seconds / 0.05).round() as u32 {
                let step = std::time::Duration::from_millis(50);
                app.world_mut().resource_mut::<Time>().advance_by(step);
                app.update();
            }
            window_open(&app)
        };
        assert!(wait(0.5), "the movie may still be loading it");
        assert!(!wait(0.6));
        // The credits wait on the body for another look.
        assert!(holds_anything(&app));
    }

    #[test]
    fn a_window_that_comes_up_late_has_the_gamepad_again() {
        let mut window = Window {
            corpse: Some(BODY),
            ..Default::default()
        };
        // One long frame is not enough.
        assert!(window.is_usable(false, 5.0));
        while window.is_usable(false, 0.05) {}
        assert!(window.is_usable(true, 0.05));
        assert!(window.is_usable(false, 0.05));
        assert!(!Window::default().is_usable(true, 0.05));
    }

    #[test]
    fn the_credits_look_like_swtor_s_item_for_them() {
        let swtor_s = ItemEntry {
            name: "Credits".into(),
            icon: "credit_chip".into(),
            quality: 2,
            ..Default::default()
        };
        let row = credits_entry(7, Some(swtor_s), 1_250);
        assert_eq!((row.id, row.stack_count), (7, 1_250));
        assert_eq!((row.icon.as_str(), row.quality), ("credit_chip", 2));
        // Without that item, or without its name.
        let nameless = ItemEntry {
            name: "cash_drop".into(),
            ..Default::default()
        };
        for item in [None, Some(nameless)] {
            let row = credits_entry(7, item, 25);
            assert_eq!((row.name.as_str(), row.quality), ("Credits", 9));
        }
    }

    #[test]
    fn the_chat_says_how_many_credits_a_body_had() {
        assert_eq!(received_credits(1), "Received: 1 credit");
        assert_eq!(received_credits(1_250), "Received: 1,250 credits");
    }

    #[test]
    fn loot_and_mission_item_ids_stay_out_of_the_bag_s() {
        // The bag's items are 9001.. and 9101..; the window's and the tab's
        // have their own high bits.
        let id = loot_item_id(EntityId(42), 3);
        assert_eq!(id >> 28, 0x7);
        assert_ne!(loot_item_id(EntityId(42), 2), id);
        assert_ne!(loot_item_id(EntityId(43), 3), id);
        assert_eq!(mission_item_id(0xe000_6576_ff76_6533) >> 28, 0x6);
    }

    #[test]
    fn a_slot_is_an_inventory_slot_s_ten_values() {
        let info = ItemInfo {
            name: "Flesh Raider Lieutenant's Key".into(),
            icon: "bonekey".into(),
            quality: 3,
            mission: true,
        };
        let args = slot_args(1, 0x6000_0001, &info, 1);
        assert_eq!(args.len(), 10);
        assert_eq!(args[0], Value::Number(1.0));
        assert_eq!(args[1], Value::Number(flash_hud::panels::ICON_TYPE_ITEM));
        assert_eq!(
            args[3],
            Value::String("Flesh Raider Lieutenant's Key".into())
        );
        assert_eq!(args[4], Value::String("bonekey".into()));
    }

    #[test]
    fn placeable_chest_resolves_name_and_position_from_interactables_and_stays_open_in_range() {
        let mut g = crate::new_game(false);
        if let Some(p) = g.world.units.iter_mut().find(|u| u.id == crate::PLAYER) {
            p.position = [0, 0, 0];
        }
        g.interactables.push(play::interact::Interactable {
            id: 1_000_042,
            name: "Security Chest".into(),
            record: "plc.esseles.security_chest".into(),
            kind: play::interact::InteractableKind::LootChest,
            position: [2.0, 0.0, 0.0],
            bounds: None,
            reach_m: play::interact::DEFAULT_INTERACT_REACH_M,
            channel_ms: 0,
            restricted: false,
            phased_out: false,
            closed: false,
            collider_index: None,
            destroys: false,
            use_ability: None,
        });

        let mut loot = CorpseLoot::default();
        let chest_id = crate::loot::chest_entity_id(1_000_042);
        loot.chests.insert(chest_id, 1_000_042);

        assert_eq!(loot_target_name(&g, &loot, chest_id), "Security Chest");
        assert_eq!(
            loot_target_position(&g, &loot, chest_id),
            Some(Vec3::new(2.0, 0.0, 0.0))
        );
        assert!(
            !is_loot_target_far(&g, &loot, chest_id),
            "chest within KEEP_OPEN_M must not immediately close"
        );

        if let Some(p) = g.world.units.iter_mut().find(|u| u.id == crate::PLAYER) {
            p.position = [1_000, 0, 0]; // 10 m away > KEEP_OPEN_M
        }
        assert!(is_loot_target_far(&g, &loot, chest_id));
    }
}
